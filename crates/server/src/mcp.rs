//! The agent's interface: one tool, `sql`, one page that says how the lake
//! works, and the skills, each saying how to do one job in it. Everything
//! else an agent reads through SQL.

use std::sync::Arc;

use rmcp::handler::server::skill_catalog::SkillCatalog;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, GetSkillRequestParams,
    GetSkillResult, Implementation, InitializeRequestParams, InitializeResult, ListResourcesResult,
    ListSkillsResult, ListToolsResult, PaginatedRequestParams, ProtocolVersion,
    ReadResourceDirectoryRequestParams, ReadResourceDirectoryResult, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler};

use glossdb_core::{Actor, Caller, Lake};

use crate::{CallLog, wire};

/// The page an agent reads first.
pub const REFERENCE_URI: &str = "doc://glossdb/reference.md";
pub const REFERENCE: &str = include_str!("reference.md");

const INSTRUCTIONS: &str = "A DuckDB lake (DuckLake) behind one tool, `sql`. Write DuckDB SQL as you \
know it. Four things differ from a plain database: a call is one transaction, and one that changes \
anything carries a `reason`; a comment is a JSON object of stated facts, each key a declared \
property; a file is read by a load, not by a query; a view whose comment carries `table`, `check` \
or `measure` has its result kept by the server and brought up to date when something it reads \
changes. Read `doc://glossdb/reference.md` before the first write: it is short, and the lake \
refuses what breaks its rules. The server's skills say how to do one job here: `explore` (look before building), `agree` (a data contract with the owner, before the build), `build` (an output table a person can sign), `reload` (the next delivery: what changed, can it be trusted), `audit` (how a value came about, from the lake alone). Use the one that fits \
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
        Ok(ListToolsResult {
            tools: vec![self.tool(bound(&context).as_deref())],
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
