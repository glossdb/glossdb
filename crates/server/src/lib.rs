//! The interfaces of one lake: `/mcp` for agents, `/read` and `/write` for people and programs, and the
//! card a person answers questions in.
//!
//! The interface says what kind of caller speaks: the agent interface stamps an agent, the others a
//! person. This build serves the interfaces open (`GLOSSDB_INSECURE_OPEN=true`): a caller is named by
//! the header [`ACTOR_HEADER`] where it sends one, else [`INSECURE_DEV_MODE`], and nothing is verified.
//! It has no sign-in.

#![warn(clippy::unwrap_used)]

pub mod card;
mod form;
mod mcp;
mod proposal;
pub mod skills;
mod wire;

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use glossdb_core::Lake;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::json;

pub use mcp::{LakeMcp, REFERENCE, REFERENCE_URI};
pub use rmcp::handler::server::skill_catalog::SkillCatalog;

/// What every caller is named while the interfaces are served open.
pub const INSECURE_DEV_MODE: &str = "insecure_dev_mode";

/// The header in which a caller names itself while the interfaces are served open.
pub const ACTOR_HEADER: &str = "x-glossdb-actor";

/// Who speaks, as the lake's snapshot records it: `agent:<name>` or `person:<name>`.
#[derive(Clone)]
pub struct Caller(pub String);

#[derive(serde::Deserialize)]
struct WriteParams {
    reason: Option<String>,
}

fn failed(e: &glossdb_engine::Error) -> Response {
    (wire::status(e), Json(wire::error(e))).into_response()
}

/// A reading call: statements in the body, the rows of each in the answer.
async fn read(State(lake): State<Arc<Lake>>, body: String) -> Response {
    // the engine's token is cancelled when this future is dropped: a caller that goes stops its read
    match lake
        .read_for_caller(glossdb_engine::Caller::new(), &body)
        .await
    {
        Ok(results) => Json(wire::Read { results }).into_response(),
        Err(e) => failed(&e),
    }
}

/// A writing call: statements in the body, why as `?reason=`.
async fn write(
    State(lake): State<Arc<Lake>>,
    Query(params): Query<WriteParams>,
    Extension(Caller(actor)): Extension<Caller>,
    body: String,
) -> Response {
    let Some(reason) = params
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    else {
        let message = "a writing call says why: add ?reason=";
        return (StatusCode::BAD_REQUEST, Json(json!({ "message": message }))).into_response();
    };
    match lake.write(&actor, reason, &body).await {
        Ok(answer) => Json(wire::answer(&answer)).into_response(),
        Err(e) => failed(&e),
    }
}

/// Open access: the interface says the kind of caller, and the caller may name itself in
/// [`ACTOR_HEADER`]; unnamed, it is [`INSECURE_DEV_MODE`]. Nothing is verified either way.
async fn stamp(
    kind: &'static str,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let name = request
        .headers()
        .get(ACTOR_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(INSECURE_DEV_MODE);
    let caller = Caller(format!("{kind}:{name}"));
    request.extensions_mut().insert(caller);
    next.run(request).await
}

/// What stands in for a chat's bridge when a card is opened as a page:
/// the card's tools over HTTP, and the line it would put into the
/// conversation shown under it.
const PAGE_HOST: &str = r#"globalThis.ExtApps = { App: class {
  async connect() {}
  getHostContext() { return { theme: matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light" }; }
  async callServerTool(call) {
    const response = await fetch(location.pathname, { method: "POST",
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

/// The card of a source or output as a page of its own: `/<schema>/ask`.
async fn card_page(
    State(lake): State<Arc<Lake>>,
    axum::extract::Path(schema): axum::extract::Path<String>,
) -> Response {
    // a page for a source or output the lake holds; any other address is not found
    let there = format!(
        "SELECT 1 AS there FROM gloss.schemas WHERE part = '' AND schema_name = {}",
        card::quoted(&schema)
    );
    match card::rows(&lake, "", &there).await {
        Ok(found) if !found.is_empty() => {}
        _ => return StatusCode::NOT_FOUND.into_response(),
    }
    let host = format!(
        "globalThis.CARD_SCHEMA = {};\n{PAGE_HOST}",
        // inside a script element: no `<` of the name may end the element
        serde_json::Value::String(schema)
            .to_string()
            .replace('<', "\\u003c")
    );
    axum::response::Html(card::page(Some(&host))).into_response()
}

#[derive(serde::Deserialize)]
struct CardCall {
    name: String,
    #[serde(default)]
    arguments: serde_json::Map<String, serde_json::Value>,
}

/// The card's tool, called by the page of a source or output. The address says whose questions: what the call
/// names as its path does not count.
async fn card_tool(
    State(lake): State<Arc<Lake>>,
    axum::extract::Path(schema): axum::extract::Path<String>,
    Extension(Caller(actor)): Extension<Caller>,
    Json(mut call): Json<CardCall>,
) -> Response {
    if call.name != card::CARD {
        return StatusCode::NOT_FOUND.into_response();
    }
    call.arguments.insert(
        "path".to_string(),
        format!("{schema}/{}", card::ASK_PATH).into(),
    );
    let html = card::fragment(&lake, &actor, &call.arguments).await;
    Json(json!({ "structuredContent": card::html(html) })).into_response()
}

/// The interfaces, served open.
pub fn router(
    lake: Arc<Lake>,
    skills: Arc<SkillCatalog>,
    allowed_hosts: Option<Vec<String>>,
) -> Router {
    let health = Arc::clone(&lake);
    // Stateless for every revision of the protocol: no session id, no GET stream, a JSON response. A
    // request without the version marker is served at the server's own revision.
    let mut config = StreamableHttpServerConfig::default();
    config.json_response = true;
    config.legacy_session_mode = false;
    config.stateless_protocol_metadata_required = false;
    if let Some(hosts) = allowed_hosts {
        config.allowed_hosts = hosts;
    }
    let mcp = {
        let lake = Arc::clone(&lake);
        StreamableHttpService::new(
            move || Ok(LakeMcp::new(Arc::clone(&lake), Arc::clone(&skills))),
            Arc::new(NeverSessionManager::default()),
            config,
        )
    };
    let person = Router::new()
        .route("/read", post(read))
        .route("/write", post(write))
        .route("/{schema}/ask", get(card_page).post(card_tool))
        .with_state(lake)
        .layer(axum::middleware::from_fn(|request, next| {
            stamp("person", request, next)
        }));
    let agent = Router::new()
        .nest_service("/mcp", mcp)
        .layer(axum::middleware::from_fn(|request, next| {
            stamp("agent", request, next)
        }));
    Router::new()
        .merge(person)
        .merge(agent)
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .route(
            "/healthz",
            get(move || async move {
                match health.read(glossdb_engine::Caller::new(), "SELECT 1").await {
                    Ok(_) => (StatusCode::OK, "ok"),
                    Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "the lake does not answer"),
                }
            }),
        )
}
