//! The agent's interface: one tool, `sql`, one page that says how the lake
//! works, and the skills, each saying how to do one job in it. Everything
//! else an agent reads through SQL.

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

use glossdb_core::{Actor, Caller, Lake};

use crate::{CallLog, card, wire};

/// The page an agent reads first.
pub const REFERENCE_URI: &str = "doc://glossdb/reference.md";
pub const REFERENCE: &str = include_str!("reference.md");

const INSTRUCTIONS: &str = "A DuckDB lake (DuckLake) behind one tool, `sql`. Write DuckDB SQL as you \
know it. Four things differ from a plain database: a call is one transaction, and one that changes \
anything carries a `reason`; a comment is a JSON object of stated facts, each key a declared \
property; a file is read by a load, not by a query; a view whose comment carries `table`, `check` \
or `measure` has its result kept by the server and brought up to date when something it reads \
changes. A top-level schema is a source or a data contract; its steps live in its part \
`_build` and its checks in `_checks`. Read `doc://glossdb/reference.md` before the first write: it is short, and the lake \
refuses what breaks its rules. The server's skills say how to do one job here: `explore` (look before building), `agree` (a data contract with the owner, before the build), `build` (an output table a person can sign), `reload` (the next delivery: what changed, can it be trusted), `quality` (what a table must hold, stated and checked at every load), `audit` (how a value came about, from the lake alone). Use the one that fits \
the task; where your client does not list them as skills, read `skill://<name>/SKILL.md` as a \
resource.";

pub struct LakeMcp {
    lake: Arc<Lake>,
    log: Arc<CallLog>,
    skills: Arc<SkillCatalog>,
}

impl LakeMcp {
    pub fn new(lake: Arc<Lake>, log: Arc<CallLog>, skills: Arc<SkillCatalog>) -> Self {
        LakeMcp { lake, log, skills }
    }

    fn tool(&self, bound: Option<&str>) -> Tool {
        let opens = match bound {
            Some(schema) => format!("Every call opens on the schema `{schema}`."),
            None => "A call opens on no schema: name tables as `<schema>.<table>`, or begin the \
                     call with `USE <schema>;`."
                .to_string(),
        };
        let serde_json::Value::Object(schema) = serde_json::json!({
            "type": "object",
            "properties": {
                "statements": {
                    "type": "string",
                    "description": "DuckDB SQL statements, `;`-separated. One call is one transaction."
                },
                "reason": {
                    "type": "string",
                    "description": "Why this call changes the lake, in one sentence for the person \
                                    who reads the history. Required when a statement changes \
                                    anything; left out for a read."
                }
            },
            "required": ["statements"]
        }) else {
            unreachable!("literal object")
        };
        Tool::new(
            "sql",
            format!(
                "Run DuckDB SQL on the lake. {opens} One outcome per statement: a read is \
                 `{{columns, rows, row_count, truncated}}` with rows capped at {}; anything else is \
                 `{{done}}`. A call that changes the lake needs `reason` and is stored whole or not \
                 at all; a refusal says what to change. The result closes with the snapshot, the \
                 facts stated, what changed table by table, the checks that are not green and the \
                 measures that moved. How the lake works: \
                 `doc://glossdb/reference.md`.",
                self.lake.row_cap()
            ),
            schema,
        )
    }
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
    let none = || object(serde_json::json!({ "type": "object", "properties": {} }));
    let mut ask = Tool::new(
        card::ASK,
        "Put the open questions before the person, as a card in the conversation. Write the \
         questions into `gloss.question` first, then call this. A question has its `subjects`, \
         its `evidence`, and one of three shapes. (1) `form`: the fields the person settles, as \
         MCP describes the form of an elicitation, `{\"properties\": {\"<field>\": {\"type\": \
         \"string\", \"title\": \"…\", \"enum\": [\"…\"], \"default\": \"…\"}}, \"required\": \
         [\"<field>\"]}`, with `string`, `number`, `integer`, `boolean`, a choice (`enum`) or \
         several (`array` of `enum`); a field's `default` is what you would assume. One choice \
         field, or one `boolean` for a yes/no, is answered with one click. (2) `proposal`: the \
         name of a table you declared, `<schema>.<table>`. The card shows it column by column \
         with what you stated about each, and the person keeps, leaves out, renames or remarks \
         on each column and says what is missing. Use it for a table and its columns; it needs \
         no form. (3) Neither: the person answers in their own words. Every question lets the \
         person write a remark or say that they do not know, so add no field for that. Write \
         for a person: no ids. Each answer is their decision in `gloss.decision`: `value` \
         holds the fields as JSON, or for a proposal what they changed (`drop`, `rename`, \
         `notes`, `missing`); `note` what they wrote beside or in place of that. After the \
         call, end your turn: the person's next message says that they answered. Then read \
         `gloss.decision` and go on.",
        none(),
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
        caller: &Actor,
    ) -> Option<CallToolResult> {
        let person = card::person(caller);
        let none = serde_json::Map::new();
        let arguments = request.arguments.as_ref().unwrap_or(&none);
        let name: &str = &request.name;
        Some(match name {
            card::ASK => match card::open_count(&self.lake, &self.log, &person).await {
                Ok(0) => CallToolResult::success(vec![ContentBlock::text(
                    "No question is open. Write the questions into gloss.question first.",
                )]),
                Ok(open) => match card::unreadable(&self.lake, &self.log, &person).await {
                    Ok(unreadable) if !unreadable.is_empty() => {
                        CallToolResult::error(vec![ContentBlock::text(format!(
                            "The card cannot show these as written. Write them again:\n{}",
                            unreadable.join("\n")
                        ))])
                    }
                    _ => CallToolResult::success(vec![ContentBlock::text(format!(
                        "{open} open questions are before the person in a card. End your turn and \
                     wait for their message; then read gloss.decision. Where nobody is there to \
                     answer now, go on with what you stated as your assumption: the questions \
                     wait in the lake for whoever decides them, and your report names them."
                    ))]),
                },
                Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
            },
            card::CARD => {
                let html = card::fragment(&self.lake, &self.log, &person, arguments).await;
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
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let mut tools = vec![self.tool(bound(&context).as_deref())];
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
        if request.name != "sql" {
            return Err(McpError::invalid_params(
                format!("unknown tool `{}`", request.name),
                None,
            ));
        }
        let argument = |name: &str| {
            request
                .arguments
                .as_ref()
                .and_then(|arguments| arguments.get(name))
                .and_then(|v| v.as_str())
        };
        let statements = argument("statements")
            .ok_or_else(|| McpError::invalid_params("`statements` (string) is required", None))?;
        let reason = argument("reason");
        let actor = caller(&context)?;
        let bound = bound(&context);
        let called = crate::call(
            &self.lake,
            &self.log,
            "mcp",
            actor,
            bound.as_deref(),
            statements,
            reason,
        )
        .await;
        // A refused call is the agent's business, not the transport's:
        // an error result with what to change, never a protocol error.
        Ok(match called {
            Ok(called) => match wire::outcomes_json(&called.outcomes) {
                Ok(outcomes) => CallToolResult::success(vec![
                    ContentBlock::text(outcomes.to_string()),
                    ContentBlock::text(wire::closing(&called).to_string()),
                ]),
                Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
            },
            Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("refused: {e}"))]),
        }
        .into())
    }
}

/// The caller the interface stamped on the request.
fn caller(context: &RequestContext<RoleServer>) -> Result<Actor, McpError> {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Caller>())
        .map(|caller| caller.0.clone())
        .ok_or_else(|| McpError::internal_error("the interface stamped no caller", None))
}

/// The schema a bound interface was opened on, `/{schema}/mcp`.
#[derive(Clone)]
pub struct Bound(pub String);

fn bound(context: &RequestContext<RoleServer>) -> Option<String> {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Bound>())
        .map(|bound| bound.0.clone())
}

/// The bound interface's way in: the URL's first segment names the schema.
pub async fn bind(
    axum::extract::Path(schema): axum::extract::Path<String>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    request.extensions_mut().insert(Bound(schema));
    next.run(request).await
}
