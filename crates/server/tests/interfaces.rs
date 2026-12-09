//! The interfaces on a lake in a temporary folder: the two tools over MCP, the two calls over HTTP, and
//! the card.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use glossdb_core::Lake;
use glossdb_engine::Limits;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Served {
    app: axum::Router,
    _dir: tempfile::TempDir,
}

fn served() -> Served {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        connections: 4,
        wait: Duration::from_secs(5),
        deadline: Duration::from_secs(120),
        answer_rows: 1000,
        answer_chars: 60_000,
    };
    let catalog = dir.path().join("catalog.ducklake").display().to_string();
    let data = format!("{}/", dir.path().join("warehouse").display());
    let lake = Arc::new(Lake::open(&catalog, &data, limits).unwrap());
    let skills =
        Arc::new(glossdb_server::skills::catalog(&dir.path().join("skills"), &[]).unwrap());
    Served {
        app: glossdb_server::router(lake, skills, None),
        _dir: dir,
    }
}

impl Served {
    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, body: &str) -> (StatusCode, Value) {
        let request = Request::post(path)
            .header("x-glossdb-actor", "p")
            .body(Body::from(body.to_string()));
        self.send(request.unwrap()).await
    }

    /// A tool called over MCP: whether the result is an error, and its JSON.
    async fn tool(&self, name: &str, arguments: Value) -> (bool, Value) {
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
        let request = Request::post("/mcp")
            .header("host", "localhost")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("x-glossdb-actor", "a")
            .body(Body::from(call.to_string()));
        let (_, answer) = self.send(request.unwrap()).await;
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        (
            result["isError"] == true,
            serde_json::from_str(text).unwrap_or(answer.clone()),
        )
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_writes_with_a_reason_and_reads_what_it_wrote() {
    let s = served();
    let (failed, answer) = s.tool("write", json!({"statements": "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT); INSERT INTO s.t VALUES (1)", "reason": "a table"})).await;
    assert!(!failed, "{answer}");
    assert!(answer["snapshot_id"].is_i64());
    // only the statement that changed rows is named, by its number
    assert_eq!(answer["rows_changed"], json!([{"statement": 3, "rows": 1}]));
    assert_eq!(answer["state_after_call"]["tables"][0]["rows"], 1);
    assert!(answer["state_after_call"]["checks"].is_array());
    let of_call = format!(
        "SELECT author FROM lake.snapshots() WHERE snapshot_id = {}; FROM s.t",
        answer["snapshot_id"]
    );
    let (failed, read) = s.tool("read", json!({"statements": of_call})).await;
    assert!(!failed, "{read}");
    assert_eq!(read["results"][0][0]["author"], "agent:a");
    assert_eq!(read["results"][1][0]["a"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_call_answers_its_code_and_the_statement_it_stopped_at() {
    let s = served();
    let (failed, answer) = s
        .tool(
            "write",
            json!({"statements": "CREATE SCHEMA s; SELECT a FROM s.nothing", "reason": "r"}),
        )
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "statement");
    assert_eq!(answer["statement_number"], 2);
    assert!(answer["engine_error_kind"].is_string());
    let (failed, answer) = s
        .tool("read", json!({"statements": "CREATE SCHEMA s"}))
        .await;
    assert!(failed);
    assert_eq!(answer["code"], "statement");
    // a write without its reason is not a call: the protocol's own error
    let (_, answer) = s
        .tool("write", json!({"statements": "CREATE SCHEMA s"}))
        .await;
    assert!(answer["error"]["code"].is_i64(), "{answer}");
    let (_, read) = s.tool("read", json!({"statements": "SELECT count(*) AS n FROM duckdb_schemas() WHERE database_name = 'lake' AND schema_name = 's'"})).await;
    assert_eq!(read["results"][0][0]["n"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn over_http_a_person_writes_and_reads_and_the_code_is_the_status() {
    let s = served();
    let (status, answer) = s
        .post(
            "/write?reason=a%20table",
            "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT)",
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let snapshot = answer["snapshot_id"].as_i64().unwrap();
    let (status, read) = s
        .post(
            "/read",
            &format!("SELECT author FROM lake.snapshots() WHERE snapshot_id = {snapshot}"),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read["results"][0][0]["author"], "person:p");
    assert_eq!(
        s.post("/write", "CREATE SCHEMA r").await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, failed) = s.post("/read", "FROM s.nothing").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(failed["code"], "statement");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_answers_a_question_in_the_card_and_the_decision_is_stored_under_their_name() {
    let s = served();
    let form = r#"{"properties": {"u": {"type": "string", "enum": ["x", "y"], "default": "x"}}, "required": ["u"]}"#;
    let asked = format!(
        "CREATE SCHEMA s; INSERT INTO s._gloss.question (question_id, subjects, question, form) VALUES ('q1', [['s', 't', 'a']], 'x or y?', '{form}')"
    );
    assert_eq!(
        s.post("/write?reason=asked", &asked).await.0,
        StatusCode::OK
    );
    let card = |arguments: Value| {
        Request::post("/card/tool")
            .header("content-type", "application/json")
            .header("x-glossdb-actor", "p")
            .body(Body::from(
                json!({"name": "card", "arguments": arguments}).to_string(),
            ))
            .unwrap()
    };
    let (_, shown) = s.send(card(json!({"path": "ask", "method": "GET"}))).await;
    let html = shown["structuredContent"]["html"].as_str().unwrap();
    // only a card the server rendered holds the token an answer needs
    let token = html
        .split("name=\"token\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let (status, _) = s.send(card(json!({"path": "ask", "method": "POST", "schema_name": "s", "question_id": "q1", "token": token, "f.u": "y"}))).await;
    assert_eq!(status, StatusCode::OK);
    let (_, read) = s.post("/read", "SELECT d.answer, d.value::VARCHAR AS value, n.author FROM gloss.decision d JOIN lake.snapshots() n ON n.snapshot_id = d.snapshot_id; SELECT count(*) AS n FROM gloss.question_open").await;
    let decision = &read["results"][0][0];
    assert_eq!(decision["author"], "person:p");
    assert_eq!(
        serde_json::from_str::<Value>(decision["value"].as_str().unwrap()).unwrap()["u"],
        "y"
    );
    assert_eq!(read["results"][1][0]["n"], 0);
    // without the token nothing is stored
    let (_, refused) = s
        .send(card(
            json!({"path": "ask", "method": "POST", "schema_name": "s", "question_id": "q1", "token": "0", "f.u": "x"}),
        ))
        .await;
    assert!(refused["structuredContent"]["html"].is_string());
    let (_, read) = s
        .post("/read", "SELECT count(*) AS n FROM gloss.decision")
        .await;
    assert_eq!(read["results"][0][0]["n"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_shows_an_output_view_column_by_column_with_what_is_stated() {
    let s = served();
    let made = "CREATE SCHEMA s; CREATE TABLE s.t (a BIGINT, n VARCHAR); CREATE SCHEMA c; \
                CREATE VIEW c.o AS SELECT a, n FROM s.t; COMMENT ON COLUMN c.o.n IS '{\"description\": \"d\"}'; \
                INSERT INTO c._gloss.question (question_id, subjects, question, proposal) VALUES ('q1', [['c', 'o']], 'right?', 'c.o')";
    assert_eq!(
        s.post("/write?reason=proposed", made).await.0,
        StatusCode::OK
    );
    let card = Request::post("/card/tool")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"name": "card", "arguments": {"path": "ask", "method": "GET"}}).to_string(),
        ));
    let (_, shown) = s.send(card.unwrap()).await;
    let html = shown["structuredContent"]["html"].as_str().unwrap();
    assert!(
        html.contains("data-column=\"a\"") && html.contains("data-column=\"n\""),
        "{html}"
    );
}
