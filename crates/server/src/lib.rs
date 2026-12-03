//! The interfaces of one lake: `/mcp` and `/<schema>/mcp` for agents,
//! `/query` and `/<schema>/query` for people, and the record of every
//! call either makes.
//!
//! The interface says what kind of caller speaks: the agent interfaces
//! stamp an agent, the query endpoint a person. This build serves the
//! interfaces open (`GLOSSDB_INSECURE_OPEN=true`): a caller is named by
//! the header [`ACTOR_HEADER`] where it sends one, else
//! [`INSECURE_DEV_MODE`], and nothing is verified. It has no sign-in.

#![warn(clippy::unwrap_used)]

pub mod card;
mod form;
mod mcp;
mod proposal;
pub mod skills;
mod wire;

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use glossdb_core::{Actor, ActorKind, Called, Caller, Lake, Outcome, Refusal};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::json;

pub use mcp::{LakeMcp, REFERENCE, REFERENCE_URI};
pub use rmcp::handler::server::skill_catalog::SkillCatalog;

/// What every caller is named while the interfaces are served open.
pub const INSECURE_DEV_MODE: &str = "insecure_dev_mode";

/// The record of every call: one JSON line each. What was asked, by
/// whom, why, and what came of it.
pub struct CallLog {
    file: Mutex<Option<std::fs::File>>,
}

impl CallLog {
    /// Appends to `calls.jsonl` under `workspace`.
    pub fn open(workspace: &Path) -> std::io::Result<CallLog> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(workspace.join("calls.jsonl"))?;
        Ok(CallLog {
            file: Mutex::new(Some(file)),
        })
    }

    /// A log that keeps nothing.
    pub fn none() -> CallLog {
        CallLog {
            file: Mutex::new(None),
        }
    }

    fn record(&self, line: &serde_json::Value) {
        if let Ok(mut guard) = self.file.lock()
            && let Some(file) = guard.as_mut()
            && let Err(e) = writeln!(file, "{line}")
        {
            tracing::warn!(error = %e, "a call was not recorded");
        }
    }
}

/// Records a call whose caller went before the answer: a read is then
/// interrupted, a write runs to its end and the lake's history has it.
struct Left<'a> {
    log: &'a CallLog,
    line: Option<serde_json::Value>,
}

impl Drop for Left<'_> {
    fn drop(&mut self) {
        if let Some(line) = self.line.take() {
            self.log.record(&line);
        }
    }
}

/// One call through an interface, recorded whatever came of it.
pub(crate) async fn call(
    lake: &Lake,
    log: &CallLog,
    interface: &str,
    actor: Actor,
    schema: Option<&str>,
    statements: &str,
    reason: Option<&str>,
) -> Result<Called, Refusal> {
    let started = std::time::Instant::now();
    let mut left = Left {
        log,
        line: Some(json!({
            "interface": interface,
            "actor": actor.author(),
            "schema": schema,
            "reason": reason,
            "statements": statements,
            "outcome": { "status": "caller_left" },
        })),
    };
    let called = lake.call(actor.clone(), schema, statements, reason).await;
    left.line = None;
    let mut line = json!({
        "at": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        "interface": interface,
        "actor": actor.author(),
        "schema": schema,
        "reason": reason,
        "statements": statements,
        "ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    });
    match &called {
        Ok(called) => {
            line["outcome"] = wire::closing(called);
        }
        Err(e) => {
            line["outcome"] =
                json!({ "status": "refused", "code": e.code(), "reason": e.to_string() });
            tracing::warn!(actor = %actor.author(), error = %e, "refused");
        }
    }
    log.record(&line);
    called
}

#[derive(Clone)]
struct Interfaces {
    lake: Arc<Lake>,
    log: Arc<CallLog>,
}

#[derive(serde::Deserialize)]
struct QueryParams {
    reason: Option<String>,
}

fn status_of(e: &Refusal) -> StatusCode {
    match e.code() {
        Some("unknown_schema") => StatusCode::NOT_FOUND,
        // the writer's queue is full, or writes are paused: send it again
        Some("busy" | "paused" | "conflict") => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    }
}

/// The query endpoint for people: statements in the body, a write's
/// reason as `?reason=`. One read answers its rows, uncapped by the
/// interface, as a JSON array; anything else answers the outcomes and
/// what the call left.
async fn query(
    State(interfaces): State<Interfaces>,
    schema: Option<axum::extract::Path<String>>,
    Query(params): Query<QueryParams>,
    Extension(Caller(actor)): Extension<Caller>,
    body: String,
) -> Response {
    let schema = schema.map(|s| s.0);
    let called = call(
        &interfaces.lake,
        &interfaces.log,
        "query",
        actor,
        schema.as_deref(),
        &body,
        params.reason.as_deref(),
    )
    .await;
    let called = match called {
        Ok(called) => called,
        Err(e) => {
            return (
                status_of(&e),
                Json(json!({ "error": e.to_string(), "code": e.code() })),
            )
                .into_response();
        }
    };
    let rendered = match called.outcomes.as_slice() {
        [Outcome::Rows { batches, .. }] if !called.wrote => wire::rows_json(batches),
        _ => wire::outcomes_json(&called.outcomes)
            .map(|outcomes| json!({ "outcomes": outcomes, "call": wire::closing(&called) })),
    };
    match rendered {
        Ok(body) => Json(body).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response(),
    }
}

async fn schemas(State(interfaces): State<Interfaces>) -> Response {
    match interfaces.lake.schemas().await {
        Ok(schemas) => Json(json!({ "schemas": schemas })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// The header in which a caller names itself while the interfaces are
/// served open.
pub const ACTOR_HEADER: &str = "x-glossdb-actor";

/// Open access: the interface says the kind of caller, and the caller may
/// name itself in [`ACTOR_HEADER`]; unnamed, it is [`INSECURE_DEV_MODE`].
/// Nothing is verified either way.
async fn stamp(
    kind: ActorKind,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let id = request
        .headers()
        .get(ACTOR_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(INSECURE_DEV_MODE)
        .to_string();
    request.extensions_mut().insert(Caller(Actor { kind, id }));
    next.run(request).await
}

/// What stands in for a chat's bridge when a card is opened as a page:
/// the card's tools over HTTP, and the line it would put into the
/// conversation shown under it.
const PAGE_HOST: &str = r#"globalThis.ExtApps = { App: class {
  async connect() {}
  getHostContext() { return { theme: matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light" }; }
  async callServerTool(call) {
    const response = await fetch("/card/tool", { method: "POST",
      headers: { "content-type": "application/json" }, body: JSON.stringify(call) });
    return response.json();
  }
  sendMessage(message) {
    const said = document.createElement("p");
    said.id = "said";
    said.className = "about";
    said.textContent = message.content[0].text;
    document.body.append(said);
  }
} };"#;

/// The card as a page of its own.
async fn card_page() -> Response {
    axum::response::Html(card::page(Some(PAGE_HOST))).into_response()
}

#[derive(serde::Deserialize)]
struct CardCall {
    name: String,
    #[serde(default)]
    arguments: serde_json::Map<String, serde_json::Value>,
}

/// One of the card's tools, called by the page.
async fn card_tool(
    State(interfaces): State<Interfaces>,
    Extension(Caller(actor)): Extension<Caller>,
    Json(call): Json<CardCall>,
) -> Response {
    let (lake, log) = (&interfaces.lake, &interfaces.log);
    if call.name != card::CARD {
        return StatusCode::NOT_FOUND.into_response();
    }
    let html = card::fragment(lake, log, &actor, &call.arguments).await;
    Json(json!({ "structuredContent": card::html(html) })).into_response()
}

/// The interfaces, served open: a fixed name in place of a verified one,
/// the interface still saying which kind of caller speaks.
pub fn router(
    lake: Arc<Lake>,
    log: Arc<CallLog>,
    skills: Arc<SkillCatalog>,
    allowed_hosts: Option<Vec<String>>,
) -> Router {
    let health = Arc::clone(&lake);
    // Stateless for every revision of the protocol: no session id, no
    // GET stream, a JSON response. A request without the version marker
    // is served at the server's own revision.
    let mut config = StreamableHttpServerConfig::default();
    config.json_response = true;
    config.legacy_session_mode = false;
    config.stateless_protocol_metadata_required = false;
    if let Some(hosts) = allowed_hosts {
        config.allowed_hosts = hosts;
    }
    let mcp = {
        let lake = Arc::clone(&lake);
        let log = Arc::clone(&log);
        StreamableHttpService::new(
            move || {
                Ok(LakeMcp::new(
                    Arc::clone(&lake),
                    Arc::clone(&log),
                    Arc::clone(&skills),
                ))
            },
            Arc::new(NeverSessionManager::default()),
            config,
        )
    };
    let interfaces = Interfaces { lake, log };
    let person = Router::new()
        .route("/", get(schemas))
        .route("/query", post(query))
        .route("/{schema}/query", post(query))
        .route("/card/ask", get(card_page))
        .route("/card/tool", post(card_tool))
        .with_state(interfaces)
        .layer(axum::middleware::from_fn(
            |request: axum::extract::Request, next: axum::middleware::Next| {
                stamp(ActorKind::Person, request, next)
            },
        ));
    let agent = Router::new()
        .nest_service("/mcp", mcp.clone())
        .merge(
            Router::new()
                .nest_service("/{schema}/mcp", mcp)
                .route_layer(axum::middleware::from_fn(mcp::bind)),
        )
        .layer(axum::middleware::from_fn(
            |request: axum::extract::Request, next: axum::middleware::Next| {
                stamp(ActorKind::Agent, request, next)
            },
        ));
    Router::new()
        .merge(person)
        .merge(agent)
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .route(
            "/healthz",
            get(move || async move {
                if health.answers().await {
                    (axum::http::StatusCode::OK, "ok")
                } else {
                    (
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        "the lake does not answer",
                    )
                }
            }),
        )
}
