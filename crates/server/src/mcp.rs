//! The agent's interface: two tools, `read` and `write`, one page that says how the lake works, and the
//! skills, each saying how to do one job in it. Everything else an agent reads through SQL.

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

/// The page an agent reads first.
pub const REFERENCE_URI: &str = "doc://glossdb/reference.md";
pub const REFERENCE: &str = include_str!("reference.md");

const INSTRUCTIONS: &str = "A DuckDB lake (DuckLake) behind two tools: `read` and `write`. Write DuckDB \
SQL as you know it. A `write` is one transaction and says why; who and why go into the lake's history. \
Nothing is refused but what the engine itself refuses, and a view the server cannot read the lineage \
of: what is wrong shows in the answer, as the state \
of what the call touched. A comment is a JSON object of stated facts. A top-level schema is a source \
or a data contract; a source's files are read on a load. Read `doc://glossdb/reference.md` before the \
first write: it is short. The server's skills say how to do one job here; where your client does not \
list them as skills, read `skill://<name>/SKILL.md` as a resource.";

pub struct LakeMcp {
    lake: Arc<Lake>,
    skills: Arc<SkillCatalog>,
}

impl LakeMcp {
    pub fn new(lake: Arc<Lake>, skills: Arc<SkillCatalog>) -> Self {
        LakeMcp { lake, skills }
    }
}

/// The two tools every call goes through.
fn sql_tools() -> Vec<Tool> {
    let statements = serde_json::json!({
        "type": "string",
        "description": "DuckDB SQL statements, `;`-separated. Name tables as `<schema>.<table>`."
    });
    let read = Tool::new(
        "read",
        "Run DuckDB SQL that reads the lake. The statements run in one read-only transaction: a \
         temporary table works, a change to the lake is stopped by the engine, nothing is stored. \
         The answer is `{results}`: the rows of each statement, up to 1,000 rows of one statement \
         and a size a client takes; `cut` then names the statement that had more. A table, a view or a check as of an \
         earlier snapshot: `FROM <schema>.<name> AT (VERSION => <snapshot_id>)`. A failed call \
         answers `{code, engine_error_kind, message, statement_number}`.",
        object(serde_json::json!({
            "type": "object",
            "properties": { "statements": statements },
            "required": ["statements"]
        })),
    );
    let write = Tool::new(
        "write",
        "Run DuckDB SQL that changes the lake. The call is one transaction, stored whole or not at \
         all, with who called and `reason` in the lake's history. The answer is `{snapshot_id, \
         rows_changed, state_after_call, failed_after_call}`. `state_after_call` is the state, \
         computed now, of what the call touched: `load_changed` (per table of a loaded source the \
         rows that came, went and changed, and the read that sets what came against what \
         stood), `tables` (the rows of each table and output, and \
         how many filters are stated on it), `checks` (rows each check finds, or the engine's \
         error), `filters_broken` (rows that break a stated filter, and whether it leaves them out of an \
         output; a table with filters stated and none here holds them all), `facts_not_understood` (a \
         comment's property or value the vocabulary does not know), `views_broken` (views the \
         engine no longer accepts). `failed_after_call`: a load the engine stopped. A failed call \
         answers `{code, engine_error_kind, message, statement_number}` and stored nothing; code \
         `statement`: change the statement; `busy`: send it again.",
        object(serde_json::json!({
            "type": "object",
            "properties": {
                "statements": statements,
                "reason": {
                    "type": "string",
                    "description": "Why this call changes the lake, in one sentence for the person who reads the history."
                }
            },
            "required": ["statements", "reason"]
        })),
    );
    vec![read, write]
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
        "Put the open questions of one source or contract before the person, as a card in the \
         conversation. Write the questions into `<schema>._gloss.question` first, then call this \
         with that `schema`; questions in two schemas are two calls. A question has its `subjects`, \
         its `evidence`, and one of three shapes. (1) `form`: the fields the person settles, as \
         MCP describes the form of an elicitation, `{\"properties\": {\"<field>\": {\"type\": \
         \"string\", \"title\": \"…\", \"enum\": [\"…\"], \"default\": \"…\"}}, \"required\": \
         [\"<field>\"]}`, with `string`, `number`, `integer`, `boolean`, a choice (`enum`) or \
         several (`array` of `enum`); a field's `default` is what you would assume. One choice \
         field, or one `boolean` for a yes/no, is answered with one click. (2) `proposal`: the \
         name of a table or of an output view, `<schema>.<name>`. The card shows it column by column \
         with what you stated about each, and the person keeps, leaves out, renames or remarks \
         on each column and says what is missing. Use it for an output and its columns; it needs \
         no form. (3) Neither: the person answers in their own words. Every question lets the \
         person write a remark or say that they do not know, so add no field for that. Write \
         for a person: no ids. Each answer is their decision in `<schema>._gloss.decision`: `value` \
         holds the fields as JSON, or for a proposal what they changed (`drop`, `rename`, \
         `notes`, `missing`); `note` what they wrote beside or in place of that. After the \
         call, end your turn: the person's next message says that they answered. Then read \
         `<schema>._gloss.decision` and go on.",
        object(serde_json::json!({
            "type": "object",
            "properties": { "schema": { "type": "string", "description": "The source or contract whose open questions are shown." } },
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
                        "Say whose questions: `schema` names the source or contract.",
                    )]));
                };
                match card::open_count(&self.lake, &person, schema).await {
                    // nothing to answer: a contract its owner has not accepted as it stands is shown to accept
                    Ok(0) => match card::contract(&self.lake, &person, schema).await {
                        Ok(Some(c)) if c["status"] != "active" || c["changed_since"] != 0 => {
                            CallToolResult::success(vec![ContentBlock::text(format!(
                                "No question is open in {schema}. The contract is before its owner in a card, to \
                                 accept as it stands. End your turn and wait for their message; `gloss.contract` \
                                 then says whether it is active."
                            ))])
                        }
                        _ => CallToolResult::success(vec![ContentBlock::text(format!(
                            "No question is open in {schema}. Write the questions into {schema}._gloss.question first."
                        ))]),
                    },
                    Ok(open) => match card::unreadable(&self.lake, &person, schema).await {
                        Ok(unreadable) if !unreadable.is_empty() => {
                            CallToolResult::error(vec![ContentBlock::text(format!(
                                "The card cannot show these as written. Write them again:\n{}",
                                unreadable.join("\n")
                            ))])
                        }
                        _ => {
                            // no structured part: a client hands its model that in place of the
                            // text, and the card takes the schema from the call's arguments
                            CallToolResult::success(vec![ContentBlock::text(format!(
                                "{open} open questions of {schema} are before the person in a card. End your \
                                 turn and wait for their message; then read {schema}._gloss.decision. Where \
                                 nobody is there to answer now, go on with what you stated as your assumption: \
                                 the questions wait in the lake for whoever decides them, and your report \
                                 names them."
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
        let mut tools = sql_tools();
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
                .with_description("How this lake works: the rules, and the statement for each.")
                .with_mime_type("text/markdown")
                .with_size(REFERENCE.len() as u64),
        ];
        resources.push(
            Resource::new(card::ASK_URI, "questions")
                .with_description("The card a person answers the open questions in.")
                .with_mime_type(card::APP_MIME),
        );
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
        if request.uri != REFERENCE_URI {
            return self
                .skills
                .read_resource(&request.uri)
                .map(Into::into)
                .ok_or_else(|| {
                    McpError::resource_not_found(format!("no resource at `{}`", request.uri), None)
                });
        }
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(REFERENCE, request.uri).with_mime_type("text/markdown"),
        ])
        .into())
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
        let needs =
            |name: &str| McpError::invalid_params(format!("`{name}` (string) is required"), None);
        let statements = argument("statements").ok_or_else(|| needs("statements"))?;
        let name: &str = &request.name;
        // A failed call is the agent's business, not the transport's: an error result with its code.
        let failed = |e: &glossdb_engine::Error| {
            CallToolResult::error(vec![ContentBlock::text(wire::error(e).to_string())])
        };
        let done =
            |v: serde_json::Value| CallToolResult::success(vec![ContentBlock::text(v.to_string())]);
        Ok(match name {
            "read" => match self
                .lake
                .read_for_caller(glossdb_engine::Caller::new(), statements)
                .await
            {
                Ok(read) => done(crate::wire::read(read)),
                Err(e) => failed(&e),
            },
            "write" => {
                let reason = argument("reason").ok_or_else(|| needs("reason"))?;
                let actor = caller(&context)?;
                match self.lake.write(&actor, reason, statements).await {
                    Ok(answer) => done(wire::answer(&answer)),
                    Err(e) => failed(&e),
                }
            }
            other => {
                return Err(McpError::invalid_params(
                    format!("unknown tool `{other}`"),
                    None,
                ));
            }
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
