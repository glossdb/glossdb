//! The card: a page of the server that a chat shows beside the
//! conversation (MCP Apps). A person answers the agent's open questions
//! in it. The card is one HTML file with its scripts inlined; what it
//! shows is HTML the server renders, fetched through tools that the card
//! calls and the model is not offered.

use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;

use serde_json::{Value, json};

use glossdb_core::{Actor, ActorKind, Lake};

use crate::{CallLog, form, wire};

/// Where the card is read, and the type that makes a host show it.
pub const ASK_URI: &str = "ui://glossdb/ask.html";
pub const APP_MIME: &str = "text/html;profile=mcp-app";

/// The tool an agent calls, and the one a card calls. The card's tool
/// works as a route does: `path` names what is shown, `method` says
/// whether the card reads it (`GET`) or sends a form to it (`POST`).
pub const ASK: &str = "ask";
pub const CARD: &str = "card";
pub const ASK_PATH: &str = "ask";

/// The HTML the server renders for a card, by its template. A name that
/// ends in `.html` has every value escaped unless the template says
/// otherwise.
fn templates() -> &'static minijinja::Environment<'static> {
    static TEMPLATES: OnceLock<minijinja::Environment<'static>> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        let mut all = minijinja::Environment::new();
        all.add_template("ask.html", include_str!("../templates/ask.html"))
            .expect("the server's own template parses");
        all
    })
}

fn render(template: &str, values: &Value) -> Result<String, String> {
    templates()
        .get_template(template)
        .and_then(|t| t.render(minijinja::value::Serde(values)))
        .map_err(|e| e.to_string())
}

const PAGE: &str = include_str!("../assets/ask.html");
const FIXI: &str = include_str!("../assets/vendor/fixi.js");
const BRIDGE: &str = include_str!("../assets/vendor/ext-apps.js");

/// The bridge's module with its one `export{a as B,…}` turned into
/// `globalThis.ExtApps={B:a,…}`: an inline script exports nothing.
fn bridge() -> String {
    let Some(at) = BRIDGE.rfind("export{") else {
        return BRIDGE.to_string();
    };
    let names = BRIDGE[at + "export{".len()..]
        .trim_end()
        .trim_end_matches(';')
        .trim_end_matches('}');
    let pairs: Vec<String> = names
        .split(',')
        .map(|pair| match pair.split_once(" as ") {
            Some((local, exported)) => format!("{}:{}", exported.trim(), local.trim()),
            None => format!("{0}:{0}", pair.trim()),
        })
        .collect();
    format!(
        "{}globalThis.ExtApps={{{}}};",
        &BRIDGE[..at],
        pairs.join(",")
    )
}

/// The card as one file. `host` takes the bridge's place where the card
/// is opened outside a chat.
pub fn page(host: Option<&str>) -> String {
    static WHOLE: OnceLock<String> = OnceLock::new();
    match host {
        Some(host) => PAGE
            .replace("/*__FIXI__*/", FIXI)
            .replace("/*__BRIDGE__*/", host),
        None => WHOLE
            .get_or_init(|| {
                PAGE.replace("/*__FIXI__*/", FIXI)
                    .replace("/*__BRIDGE__*/", &bridge())
            })
            .clone(),
    }
}

/// What a form of the card must send back for its answer to count: only
/// a card the server rendered holds it.
fn token(question: &str) -> String {
    static KEY: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
    let mut hasher = KEY.get_or_init(Default::default).build_hasher();
    hasher.write(question.as_bytes());
    format!("{:016x}", hasher.finish())
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
}

fn list(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The rows of one read, as the person the card speaks for.
async fn rows(lake: &Lake, log: &CallLog, person: &Actor, sql: &str) -> Result<Vec<Value>, String> {
    let called = crate::call(lake, log, "card", person.clone(), None, sql, None)
        .await
        .map_err(|e| e.to_string())?;
    let outcomes = wire::outcomes_json(&called.outcomes)?;
    Ok(outcomes
        .as_array()
        .and_then(|all| all.last())
        .and_then(|read| read.get("rows"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// The ids a person may meet in an agent's text, each with the question
/// it stands for: a question's own id, and the id of its decision.
type Refs = Vec<(String, String)>;

async fn refs(lake: &Lake, log: &CallLog, person: &Actor) -> Result<Refs, String> {
    let named = rows(
        lake,
        log,
        person,
        "SELECT q.id, q.question FROM gloss.question q \
         UNION ALL SELECT d.id, q.question FROM gloss.decision d \
         JOIN gloss.question q ON q.id = d.question_id",
    )
    .await?;
    Ok(named
        .iter()
        .filter_map(|row| {
            Some((
                text(row, "id")?.to_string(),
                text(row, "question")?.to_string(),
            ))
        })
        .collect())
}

/// An agent's text as a person reads it: an id it names is shown as the
/// question it stands for, the id kept as the reference behind it.
fn prose(written: &str, refs: &Refs) -> String {
    let mut shown = esc(written);
    for (id, question) in refs {
        if shown.contains(id.as_str()) {
            let short: String = question.chars().take(60).collect();
            let more = if question.chars().count() > 60 {
                "…"
            } else {
                ""
            };
            shown = shown.replace(
                id.as_str(),
                &format!(
                    "<span class=\"ref\" title=\"{}\">“{}{more}”</span>",
                    esc(id),
                    esc(&short)
                ),
            );
        }
    }
    shown
}

const QUESTIONS: &str = "SELECT q.id, q.subjects, q.question, q.alternatives, q.evidence, q.assumed, \
     q.form, d.answer, d.note, d.value \
     FROM gloss.question q LEFT JOIN gloss.decision d ON d.question_id = q.id";

/// One question as its template takes it.
fn view(row: &Value, refs: &Refs, problem: Option<&str>) -> Value {
    let id = text(row, "id").unwrap_or_default();
    let subjects = list(row, "subjects");
    let assumed = text(row, "assumed");
    let alternatives: Vec<String> = list(row, "alternatives")
        .into_iter()
        .filter(|a| Some(a.as_str()) != assumed)
        .collect();
    // a form that does not read is shown as a plain question
    let form = text(row, "form").and_then(|written| form::parse(written).ok());
    let given = form.as_ref().and_then(|form| {
        let value = serde_json::from_str::<Value>(text(row, "value")?).ok()?;
        Some(form.given(&value))
    });
    json!({
        "fields": form.as_ref().map(form::Form::view),
        "given": given,
        "problem": problem,
        "id": id,
        "about": subjects.iter().take(4).collect::<Vec<_>>(),
        "more": subjects.len().saturating_sub(4),
        "question_html": prose(text(row, "question").unwrap_or_default(), refs),
        "evidence_html": text(row, "evidence").map(|e| prose(e, refs)),
        "answer": text(row, "answer"),
        "note": text(row, "note"),
        "assumed": assumed,
        // nothing to pick: the answer is the person's own words
        "own_words": assumed.is_none() && alternatives.is_empty(),
        "alternatives": alternatives,
        "token": token(id),
    })
}

/// Questions as the card shows them: open with a form, or answered.
/// `now` marks an answer given in this card.
fn articles(
    rows: &[Value],
    now: bool,
    refs: &Refs,
    problem: Option<&str>,
) -> Result<String, String> {
    let questions: Vec<Value> = rows.iter().map(|row| view(row, refs, problem)).collect();
    render("ask.html", &json!({ "questions": questions, "now": now }))
}

/// The open questions, each with its form.
pub async fn questions(lake: &Lake, log: &CallLog, person: &Actor) -> Result<String, String> {
    let open = rows(
        lake,
        log,
        person,
        &format!("{QUESTIONS} WHERE d.id IS NULL ORDER BY q.snapshot_id, q.rowid"),
    )
    .await?;
    let refs = refs(lake, log, person).await?;
    articles(&open, false, &refs, None)
}

/// How many questions no person has answered.
pub async fn open_count(lake: &Lake, log: &CallLog, person: &Actor) -> Result<usize, String> {
    Ok(rows(
        lake,
        log,
        person,
        &format!("{QUESTIONS} WHERE d.id IS NULL"),
    )
    .await?
    .len())
}

/// A form of the card came back: the person's decision is stored, and
/// the question is shown as answered.
pub async fn answer(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
    arguments: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let field = |name: &str| {
        arguments
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let id = field("question_id");
    if id.is_empty() || field("token") != token(id) {
        return Err("this answer did not come from a card of this server".to_string());
    }
    let one = format!("{QUESTIONS} WHERE q.id = {}", quoted(id));
    let before = rows(lake, log, person, &one).await?;
    let Some(row) = before.first() else {
        return Err("the lake holds no such question".to_string());
    };
    let refs = refs(lake, log, person).await?;
    let note = Some(field("note").trim()).filter(|n| !n.is_empty());
    let assumed = text(row, "assumed").is_some();
    let otherwise = if assumed { "corrected" } else { "answered" };
    let (answer, note, value) = match field("choice") {
        "" => ("confirmed", None, None),
        "?" => ("unknown", note, None),
        "*" => match note {
            Some(_) => (otherwise, note, None),
            None => return Err("write what is right instead, then save".to_string()),
        },
        "form" => {
            let Some(form) = text(row, "form").and_then(|w| form::parse(w).ok()) else {
                return Err("this question has no form".to_string());
            };
            match form.read(arguments) {
                Ok((value, Some(true))) => ("confirmed", note, Some(value)),
                Ok((value, Some(false))) => ("corrected", note, Some(value)),
                Ok((value, None)) => ("answered", note, Some(value)),
                // the form again, saying what to change
                Err(problem) => return articles(&before, false, &refs, Some(&problem)),
            }
        }
        chosen => (otherwise, Some(chosen), None),
    };
    if text(row, "answer").is_none() {
        crate::call(
            lake,
            log,
            "card",
            person.clone(),
            None,
            &format!(
                "INSERT INTO gloss.decision (question_id, answer, note, value) \
                 VALUES ({}, {}, {}, {})",
                quoted(id),
                quoted(answer),
                note.map_or("NULL".to_string(), quoted),
                value.map_or("NULL".to_string(), |v| quoted(&v.to_string()))
            ),
            Some("answered in the card"),
        )
        .await
        .map_err(|e| e.to_string())?;
    }
    let after = rows(lake, log, person, &one).await?;
    articles(&after, true, &refs, None)
}

/// The open questions whose `form` does not read, each with why: what an
/// agent is told when it puts them before a person.
pub async fn unreadable_forms(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
) -> Result<Vec<String>, String> {
    let open = rows(
        lake,
        log,
        person,
        &format!("{QUESTIONS} WHERE d.id IS NULL"),
    )
    .await?;
    Ok(open
        .iter()
        .filter_map(|row| {
            let problem = form::parse(text(row, "form")?).err()?;
            Some(format!(
                "question {}: {problem}",
                text(row, "id").unwrap_or_default()
            ))
        })
        .collect())
}

/// The person a card speaks for: whoever the interface named, as a person.
pub fn person(caller: &Actor) -> Actor {
    Actor {
        kind: ActorKind::Person,
        id: caller.id.clone(),
    }
}

/// What a card asked for by its path.
pub async fn fragment(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
    arguments: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let argument = |name: &str| arguments.get(name).and_then(Value::as_str);
    match (argument("path"), argument("method").unwrap_or("GET")) {
        (Some(ASK_PATH), "GET") => questions(lake, log, person).await,
        (Some(ASK_PATH), "POST") => answer(lake, log, person, arguments).await,
        _ => Err("the card asked for something this server does not show".to_string()),
    }
}

/// A tool's answer that carries HTML for the card.
pub fn html(result: Result<String, String>) -> Value {
    match result {
        Ok(html) => json!({ "html": html }),
        Err(problem) => json!({ "html": format!("<p class=\"problem\">{}</p>", esc(&problem)) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glossdb_core::Config;

    fn field(html: &str, name: &str) -> String {
        let at = html.find(&format!("name=\"{name}\" value=\"")).unwrap() + name.len() + 15;
        html[at..at + html[at..].find('"').unwrap()].to_string()
    }

    /// A person's answer in the card is their decision in the lake; an
    /// answer that does not carry what the card was given is not stored.
    #[tokio::test]
    async fn an_answer_from_the_card_is_a_persons_decision_and_one_without_its_token_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let lake = Lake::open(Config::directory(dir.path())).await.unwrap();
        let log = CallLog::none();
        let agent = Actor {
            kind: ActorKind::Agent,
            id: "a1".into(),
        };
        lake.call(
            agent.clone(),
            None,
            "INSERT INTO gloss.question (subjects, question, alternatives, assumed) \
             VALUES (['s.t'], 'q1 <b>', ['x', 'y'], 'x')",
            Some("r1"),
        )
        .await
        .unwrap();
        let owner = person(&agent);
        let mut form = serde_json::Map::new();
        form.insert("path".into(), ASK_PATH.into());
        let shown = fragment(&lake, &log, &owner, &form).await.unwrap();
        assert!(!shown.contains("<b>"));
        assert_eq!(open_count(&lake, &log, &owner).await.unwrap(), 1);

        form.insert("method".into(), "POST".into());
        form.insert("question_id".into(), field(&shown, "question_id").into());
        form.insert("choice".into(), "y".into());
        form.insert("token".into(), "0".into());
        assert!(fragment(&lake, &log, &owner, &form).await.is_err());
        assert_eq!(open_count(&lake, &log, &owner).await.unwrap(), 1);

        form.insert("token".into(), field(&shown, "token").into());
        fragment(&lake, &log, &owner, &form).await.unwrap();
        // a second answer from an older card changes nothing
        form.insert("choice".into(), String::new().into());
        fragment(&lake, &log, &owner, &form).await.unwrap();
        let decided = rows(
            &lake,
            &log,
            &owner,
            "SELECT answer, note, actor_kind FROM gloss.decision",
        )
        .await
        .unwrap();
        assert_eq!(
            decided,
            vec![json!({ "answer": "corrected", "note": "y", "actor_kind": "person" })]
        );
    }

    /// A question with a form is answered with its fields' values; a
    /// form that leaves a required field empty is not stored.
    #[tokio::test]
    async fn a_form_is_answered_with_its_fields_values() {
        let dir = tempfile::tempdir().unwrap();
        let lake = Lake::open(Config::directory(dir.path())).await.unwrap();
        let log = CallLog::none();
        let agent = Actor {
            kind: ActorKind::Agent,
            id: "a1".into(),
        };
        lake.call(
            agent.clone(),
            None,
            r#"INSERT INTO gloss.question (subjects, question, form) VALUES (['s.t'], 'q1',
               '{"properties": {"a": {"type": "string"}, "n": {"type": "integer", "default": 3},
                 "k": {"type": "string", "enum": ["x", "y"], "default": "x"},
                 "m": {"type": "array", "items": {"type": "string", "enum": ["p", "q"]}}},
                 "required": ["a"]}'),
               (['s.t'], 'q2', '{"properties": {"a": {"type": "tree"}}}')"#,
            Some("r1"),
        )
        .await
        .unwrap();
        let owner = person(&agent);
        assert_eq!(
            unreadable_forms(&lake, &log, &owner).await.unwrap().len(),
            1
        );
        let id = rows(
            &lake,
            &log,
            &owner,
            "SELECT id FROM gloss.question WHERE question = 'q1'",
        )
        .await
        .unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let mut sent = serde_json::Map::new();
        for (name, value) in [
            ("path", ASK_PATH),
            ("method", "POST"),
            ("choice", "form"),
            ("f.n", "3"),
            ("f.k", "y"),
            ("f.m[]", r#"["p","q"]"#),
        ] {
            sent.insert(name.into(), value.into());
        }
        sent.insert("question_id".into(), id.clone().into());
        sent.insert("token".into(), token(&id).into());
        fragment(&lake, &log, &owner, &sent).await.unwrap();
        assert_eq!(open_count(&lake, &log, &owner).await.unwrap(), 2);

        sent.insert("f.a".into(), "t1".into());
        fragment(&lake, &log, &owner, &sent).await.unwrap();
        let decided = rows(
            &lake,
            &log,
            &owner,
            "SELECT answer, value FROM gloss.decision",
        )
        .await
        .unwrap();
        assert_eq!(decided[0]["answer"], "corrected");
        assert_eq!(
            serde_json::from_str::<Value>(decided[0]["value"].as_str().unwrap()).unwrap(),
            json!({ "a": "t1", "n": 3, "k": "y", "m": ["p", "q"] })
        );
    }

    /// The card is one file: its scripts are in it, and the bridge's
    /// module export has become a global.
    #[test]
    fn the_card_is_one_file_with_its_scripts_inlined() {
        let page = page(None);
        assert!(!page.contains("/*__FIXI__*/") && !page.contains("/*__BRIDGE__*/"));
        assert!(page.contains("globalThis.ExtApps={") && !page.contains("<script src"));
    }
}
