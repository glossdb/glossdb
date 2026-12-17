//! What a call answers, as JSON: the one shape both interfaces send.

use axum::http::StatusCode;
use glossdb_core::Answer;
use glossdb_engine::{Code, Error};
use serde_json::{Value, json};

/// A committed writing call: what it stored, and the state of what it touched.
pub fn answer(a: &Answer) -> Value {
    json!({
        "snapshot_id": a.snapshot_id,
        "rows_changed": a.rows_changed,
        "state_after_call": {
            "load_changed": a.state_after_call.load_changed,
            "tables": a.state_after_call.tables,
            "checks": a.state_after_call.checks,
            "filters_broken": a.state_after_call.filters_broken,
            "facts_not_understood": a.state_after_call.facts_not_understood,
            "views_broken": a.state_after_call.views_broken,
        },
        "failed_after_call": a.failed_after_call,
    })
}

/// A reading call: the rows of each statement, and before them `cut` where a statement had more rows than an answer
/// takes: a client that shows only the beginning shows that.
pub fn read(read: glossdb_core::Read) -> Value {
    if read.cut.is_empty() {
        json!({ "results": read.results })
    } else {
        json!({ "cut": read.cut, "results": read.results })
    }
}

/// The code says the caller's next move.
pub fn code(e: &Error) -> &'static str {
    match e.code {
        Code::Statement => "statement",
        Code::Busy => "busy",
        Code::Deadline => "deadline",
        Code::Gone => "gone",
        Code::Internal => "internal",
    }
}

/// A call that stored nothing: why, in the engine's words where the engine stopped it.
pub fn error(e: &Error) -> Value {
    json!({
        "code": code(e),
        "engine_error_kind": e.engine,
        "message": e.message,
        "statement_number": e.statement,
    })
}

pub fn status(e: &Error) -> StatusCode {
    match e.code {
        Code::Statement => StatusCode::UNPROCESSABLE_ENTITY,
        Code::Busy | Code::Gone => StatusCode::SERVICE_UNAVAILABLE,
        Code::Deadline => StatusCode::GATEWAY_TIMEOUT,
        Code::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
