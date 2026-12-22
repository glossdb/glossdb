//! The MCP interface for agents: one tool for SQL, one tool that shows a schema's open questions to its
//! owner, the reference page, and the skills. Everything else an agent reads through SQL.

use std::sync::Arc;

use rmcp::handler::server::skill_catalog::SkillCatalog;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, GetSkillRequestParams,
    GetSkillResult, Implementation, InitializeRequestParams, InitializeResult, ListResourcesResult,
    ListSkillsResult, ListToolsResult, MetaObject, PaginatedRequestParams, ProtocolVersion,
    ReadResourceDirectoryRequestParams, ReadResourceDirectoryResult, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler};

use glossdb_core::Lake;

use crate::{Caller, card, wire};

/// What an agent looks things up in: a resource, not a skill.
pub const REFERENCE_URI: &str = "doc://glossdb/reference.md";
pub const REFERENCE: &str = include_str!("reference.md");

/// The text every client loads in every session. Claude Code truncates it at 4,096 characters.
const INSTRUCTIONS: &str = include_str!("instructions.md");

pub struct LakeMcp {
    lake: Arc<Lake>,
    skills: Arc<SkillCatalog>,
}

impl LakeMcp {
    pub fn new(lake: Arc<Lake>, skills: Arc<SkillCatalog>) -> Self {
        LakeMcp { lake, skills }
    }
}

/// The tool every SQL call goes through.
fn sql_tool() -> Tool {
    Tool::new(
        "sql",
        "Run DuckDB SQL on the lake, in one transaction. Without `reason` the transaction is read-only \
         and the result is `{results}`: the rows of each statement. With `reason` the call may change \
         the lake, and the result is `{snapshot_id, rows_changed, state_after_call, \
         failed_after_call}`: the snapshot it created and the state of the objects it touched.",
        object(serde_json::json!({
            "type": "object",
            "properties": {
                "statements": {
                    "type": "string",
                    "description": "DuckDB SQL, no other dialect. Statements separated by `;`, tables as `<schema>.<table>`."
                },
                "reason": {
                    "type": "string",
                    "description": "Required to change the lake: why, in one sentence for the audit trail. It is stored on the snapshot with the caller's name."
                }
            },
            "required": ["statements"]
        })),
    )
}

/// A JSON object literal, as the library takes one.
fn object(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map,
        _ => unreachable!("literal object"),
    }
}

/// The tool that puts the open questions before the person, and the one
/// a card itself calls. A host shows the card named in `_meta` beside
/// the conversation; the card's own tools are not offered to the model.
fn card_tools() -> Vec<Tool> {
    let mut ask = Tool::new(
        card::ASK,
        "Show the open questions of one source or output to its owner in a card. The questions are \
         the rows of `<schema>._gloss.question`. The call returns when the card is shown; the answers \
         arrive later as rows of `<schema>._gloss.decision`.",
        object(serde_json::json!({
            "type": "object",
            "properties": { "schema": { "type": "string", "description": "The source or output whose open questions to show." } },
            "required": ["schema"]
        })),
    );
    ask.meta = Some(MetaObject(object(serde_json::json!({
        "ui": { "resourceUri": card::ASK_URI },
        "ui/resourceUri": card::ASK_URI,
        "openai/outputTemplate": card::ASK_URI,
    }))));
    let mut own = Tool::new(
        card::CARD,
        "A card's own: what it shows, as HTML, by `path` and `method`.",
        object(serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "method": { "type": "string", "enum": ["GET", "POST"] }
            },
            "required": ["path"],
            "additionalProperties": true
        })),
    );
    own.meta = Some(MetaObject(object(
        serde_json::json!({ "ui": { "visibility": ["app"] } }),
    )));
    vec![ask, own]
}

impl LakeMcp {
    /// A call of one of the card's tools.
    async fn card_call(
        &self,
        request: &CallToolRequestParams,
        caller: &str,
    ) -> Option<CallToolResult> {
        let person = card::person(caller);
        let none = serde_json::Map::new();
        let arguments = request.arguments.as_ref().unwrap_or(&none);
        let name: &str = &request.name;
        Some(match name {
            card::ASK => {
                let Some(schema) = arguments.get("schema").and_then(|v| v.as_str()) else {
                    return Some(CallToolResult::error(vec![ContentBlock::text(
                        "`schema` is required: the source or output whose questions to show.",
                    )]));
                };
                match card::open_count(&self.lake, &person, schema).await {
                    Ok(0) => CallToolResult::success(vec![ContentBlock::text(format!(
                        "No question is open in {schema}. Write the questions into {schema}._gloss.question first."
                    ))]),
                    Ok(open) => match card::unreadable(&self.lake, &person, schema).await {
                        Ok(unreadable) if !unreadable.is_empty() => {
                            CallToolResult::error(vec![ContentBlock::text(format!(
                                "The card cannot render these questions. Rewrite them:\n{}",
                                unreadable.join("\n")
                            ))])
                        }
                        Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
                        Ok(_) => {
                            // no structured part: a client hands its model that in place of the
                            // text, and the card takes the schema from the call's arguments
                            CallToolResult::success(vec![ContentBlock::text(format!(
                                "{open} open questions of {schema} are shown to the owner in a card. End your \
                                 turn and wait for the owner's message, then read {schema}._gloss.decision. \
                                 If nobody can answer now, continue with your stated assumptions: the \
                                 questions stay open in the lake, and your final report lists them."
                            ))])
                        }
                    },
                    Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
                }
            }
            card::CARD => {
                let html = card::fragment(&self.lake, &person, arguments).await;
                let mut result = CallToolResult::success(vec![ContentBlock::text("shown")]);
                result.structured_content = Some(card::html(html));
                result
            }
            _ => return None,
        })
    }
}

impl ServerHandler for LakeMcp {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_skills_with_directory_read()
                .build(),
        );
        info.server_info = Implementation::new("glossdb", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(INSTRUCTIONS.to_string());
        info
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    /// The newest revision, and the newest that still has an `initialize`
    /// handshake, which the library answers any `initialize` with.
    fn supported_protocol_versions(&self) -> std::borrow::Cow<'static, [ProtocolVersion]> {
        std::borrow::Cow::Borrowed(&[
            ProtocolVersion::LATEST_WITH_INITIALIZE,
            ProtocolVersion::LATEST,
        ])
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let mut tools = vec![sql_tool()];
        tools.extend(card_tools());
        Ok(ListToolsResult {
            tools,
            ..Default::default()
        })
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let mut resources = vec![
            Resource::new(REFERENCE_URI, "reference")
                .with_description(
                    "The SQL to create a source, metadata, an output, a check and a question, and the format of each result.",
                )
                .with_mime_type("text/markdown")
                .with_size(REFERENCE.len() as u64),
            Resource::new(card::ASK_URI, "questions")
                .with_description("The card in which the owner answers open questions.")
                .with_mime_type(card::APP_MIME),
        ];
        resources.extend(self.skills.resources());
        Ok(ListResourcesResult {
            resources,
            ..Default::default()
        })
    }

    async fn list_skills(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListSkillsResult, McpError> {
        Ok(self.skills.list_skills())
    }

    async fn get_skill(
        &self,
        request: GetSkillRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetSkillResult, McpError> {
        self.skills.get_skill(&request.uri)
    }

    async fn read_resource_directory(
        &self,
        request: ReadResourceDirectoryRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceDirectoryResult, McpError> {
        self.skills.read_resource_directory(&request.uri)
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        if request.uri == card::ASK_URI {
            return Ok(ReadResourceResult::new(vec![
                ResourceContents::text(card::page(None), request.uri)
                    .with_mime_type(card::APP_MIME),
            ])
            .into());
        }
        if request.uri == REFERENCE_URI {
            return Ok(ReadResourceResult::new(vec![
                ResourceContents::text(REFERENCE, request.uri).with_mime_type("text/markdown"),
            ])
            .into());
        }
        self.skills
            .read_resource(&request.uri)
            .map(Into::into)
            .ok_or_else(|| {
                McpError::resource_not_found(format!("no resource at `{}`", request.uri), None)
            })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        if let Some(result) = self.card_call(&request, &caller(&context)?).await {
            return Ok(result.into());
        }
        let argument = |name: &str| {
            request
                .arguments
                .as_ref()
                .and_then(|arguments| arguments.get(name))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
        };
        let name: &str = &request.name;
        if name != "sql" {
            return Err(McpError::invalid_params(
                format!("unknown tool `{name}`"),
                None,
            ));
        }
        let statements = argument("statements")
            .ok_or_else(|| McpError::invalid_params("`statements` (string) is required", None))?;
        // A failed call is the agent's business, not the transport's: an error result with its code.
        let failed = |e: &glossdb_engine::Error| {
            CallToolResult::error(vec![ContentBlock::text(wire::error(e).to_string())])
        };
        // The reason decides the transaction: with it the call may write, without it the engine
        // runs it read-only.
        Ok(match argument("reason") {
            Some(reason) => {
                let actor = caller(&context)?;
                match self.lake.write(&actor, reason, statements).await {
                    Ok(answer) => CallToolResult::success(vec![ContentBlock::text(
                        wire::answer(&answer).to_string(),
                    )]),
                    Err(e) => failed(&e),
                }
            }
            // rmcp runs this handler in a task of its own and cancels the request's token when the client goes
            None => match self
                .lake
                .read_for_caller(context.ct.clone(), statements)
                .await
            {
                Ok(results) => {
                    CallToolResult::success(vec![ContentBlock::json(wire::Read { results })?])
                }
                Err(e) => failed(&e),
            },
        }
        .into())
    }
}

/// The caller the interface stamped on the request.
fn caller(context: &RequestContext<RoleServer>) -> Result<String, McpError> {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Caller>())
        .map(|caller| caller.0.clone())
        .ok_or_else(|| McpError::internal_error("the interface stamped no caller", None))
}
