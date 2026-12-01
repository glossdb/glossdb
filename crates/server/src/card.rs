//! The card: a page of the server that a chat shows beside the
//! conversation (MCP Apps). A person answers the agent's open questions
//! in it. The card is one HTML file with its scripts inlined; what it
//! shows is HTML the server renders, fetched through tools that the card
//! calls and the model is not offered.

use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;

use serde_json::{Value, json};

use glossdb_core::{Actor, ActorKind, Lake};

use crate::{CallLog, form, proposal, wire};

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

/// What a card showed, in a few characters: a form sends it back, and
/// the server sees whether the same still stands.
fn stamp(shown: &Value) -> String {
    token(&ordered(shown).to_string())
}

/// A value with the keys of every object in order, so that the same
/// content is written the same way whichever order it was read in. A
/// list keeps its order: that of a table's columns says something.
fn ordered(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|key| (key.clone(), ordered(&map[key])))
                    .collect(),
            )
        }
        Value::Array(all) => Value::Array(all.iter().map(ordered).collect()),
        other => other.clone(),
    }
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn quoted(text: &str) -> String {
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
pub(crate) async fn rows(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
    sql: &str,
) -> Result<Vec<Value>, String> {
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

const QUESTIONS: &str = "SELECT q.id, q.subjects, q.question, q.evidence, q.form, q.proposal, d.answer, d.note, \
     d.value \
     FROM gloss.question q LEFT JOIN gloss.decision d ON d.question_id = q.id";

/// One question as its template takes it.
fn view(
    row: &Value,
    refs: &Refs,
    problem: Option<&str>,
    table: Option<&proposal::Proposal>,
) -> Value {
    let id = text(row, "id").unwrap_or_default();
    let subjects = list(row, "subjects");
    // a form that does not read is shown as a question without one
    let form = text(row, "form").and_then(|written| form::parse(written).ok());
    let value = text(row, "value").and_then(|v| serde_json::from_str::<Value>(v).ok());
    let given = match (&value, &form) {
        (Some(value), _) if text(row, "proposal").is_some() => Some(proposal::given(value)),
        (Some(value), Some(form)) => Some(form.given(value)),
        _ => None,
    };
    json!({
        "proposal": table.map(proposal::Proposal::view),
        "shown": table.map(|t| stamp(&t.shown())),
        "fields": form.as_ref().map(form::Form::view),
        "pick": form.as_ref().and_then(form::Form::pick),
        "given": given,
        "problem": problem,
        "id": id,
        "about": subjects.iter().take(4).collect::<Vec<_>>(),
        "more": subjects.len().saturating_sub(4),
        "question_html": prose(text(row, "question").unwrap_or_default(), refs),
        "evidence_html": text(row, "evidence").map(|e| prose(e, refs)),
        "answer": text(row, "answer"),
        "note": text(row, "note"),
        "token": token(id),
    })
}

/// Questions as the card shows them: open with a form, or answered.
/// `now` marks an answer given in this card.
async fn articles(
    lake: &Lake,
    log: &CallLog,
    person: &Actor,
    rows: &[Value],
    now: bool,
    problem: Option<&str>,
) -> Result<String, String> {
    let refs = refs(lake, log, person).await?;
    let mut questions = Vec::new();
    for row in rows {
        // an open question shows its table as it stands now
        let table = match text(row, "proposal") {
            Some(table) if text(row, "answer").is_none() => {
                proposal::read(lake, log, person, table).await?
            }
            _ => None,
        };
        questions.push(view(row, &refs, problem, table.as_ref()));
    }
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
    articles(lake, log, person, &open, false, None).await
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
    let note = Some(field("note").trim()).filter(|n| !n.is_empty());
    let table = match text(row, "proposal") {
        Some(table) => proposal::read(lake, log, person, table).await?,
        None => None,
    };
    let form = text(row, "form").and_then(|written| form::parse(written).ok());
    let assumed = form.as_ref().is_some_and(form::Form::assumes);
    let (answer, value) = match (field("do"), &table, &form) {
        ("?", _, _) => ("unknown", None),
        // in the person's own words, where no field fits or none is there
        ("*", _, _) | (_, None, None) => {
            if note.is_none() {
                let problem = Some("Write your answer, then save.");
                return articles(lake, log, person, &before, false, problem).await;
            }
            let proposed = assumed || table.is_some();
            (if proposed { "corrected" } else { "answered" }, None)
        }
        // the table as proposed, or what the person changed in it
        (_, Some(table), _) => {
            // the table changed under the card: the person looks again
            if field("shown") != stamp(&table.shown()) {
                let problem = Some("The table changed since this card was shown. Look again.");
                return articles(lake, log, person, &before, false, problem).await;
            }
            let mut changed = table.answered(arguments);
            let as_proposed = changed.as_object().is_some_and(serde_json::Map::is_empty);
            changed["shown"] = table.shown();
            let answer = if as_proposed && note.is_none() {
                "confirmed"
            } else {
                "corrected"
            };
            (answer, Some(changed))
        }
        (_, None, Some(form)) => match form.read(arguments) {
            Ok((value, form::Stands::AsAssumed)) if note.is_none() => ("confirmed", Some(value)),
            Ok((value, form::Stands::Changed)) => ("corrected", Some(value)),
            // nothing assumed was changed, and the person said more
            Ok((value, _)) => ("answered", Some(value)),
            // the form again, saying what to change
            Err(problem) => {
                return articles(lake, log, person, &before, false, Some(&problem)).await;
            }
        },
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
    articles(lake, log, person, &after, true, None).await
}

/// The open questions the card cannot show as written, each with why:
/// what an agent is told when it puts them before a person.
pub async fn unreadable(lake: &Lake, log: &CallLog, person: &Actor) -> Result<Vec<String>, String> {
    let open = rows(
        lake,
        log,
        person,
        &format!("{QUESTIONS} WHERE d.id IS NULL"),
    )
    .await?;
    let mut problems = Vec::new();
    for row in &open {
        let id = text(row, "id").unwrap_or_default();
        let form = text(row, "form");
        if let Some(problem) = form.and_then(|written| form::parse(written).err()) {
            problems.push(format!("question {id}: {problem}"));
        }
        if let Some(table) = text(row, "proposal") {
            if form.is_some() {
                problems.push(format!(
                    "question {id}: it has a `form` and a `proposal`. A question shows a table \
                     column by column or asks for fields, not both; put the fields in a question \
                     of their own."
                ));
            }
            if proposal::read(lake, log, person, table).await?.is_none() {
                problems.push(format!(
                    "question {id}: `proposal` names `{table}`, and the lake holds no such table. \
                     It is `<schema>.<table>` of a table declared with CREATE TABLE."
                ));
            }
        }
    }
    Ok(problems)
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
            r#"INSERT INTO gloss.question (subjects, question, form) VALUES (['s.t'], 'q1 <b>',
               '{"properties": {"k": {"type": "string", "enum": ["x", "y"], "default": "x"}}}')"#,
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
        form.insert("f.k".into(), "y".into());
        form.insert("token".into(), "0".into());
        assert!(fragment(&lake, &log, &owner, &form).await.is_err());
        assert_eq!(open_count(&lake, &log, &owner).await.unwrap(), 1);

        form.insert("token".into(), field(&shown, "token").into());
        fragment(&lake, &log, &owner, &form).await.unwrap();
        // a second answer from an older card changes nothing
        form.insert("f.k".into(), "x".into());
        fragment(&lake, &log, &owner, &form).await.unwrap();
        let decided = rows(
            &lake,
            &log,
            &owner,
            "SELECT answer, value, actor_kind FROM gloss.decision",
        )
        .await
        .unwrap();
        assert_eq!(
            decided,
            vec![json!({ "answer": "corrected", "value": r#"{"k":"y"}"#, "actor_kind": "person" })]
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
        assert_eq!(unreadable(&lake, &log, &owner).await.unwrap().len(), 1);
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

    /// A table put before a person is answered with what they changed:
    /// the columns left out and renamed, the remarks, what is missing.
    #[tokio::test]
    async fn a_proposed_table_is_answered_with_what_the_person_changed() {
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
            "CREATE SCHEMA s; CREATE TABLE s.t (a INTEGER, b VARCHAR, c DOUBLE); \
             INSERT INTO gloss.question (subjects, question, proposal) VALUES \
               (['s.t'], 'q1', 's.t'), (['s.u'], 'q2', 's.u')",
            Some("r1"),
        )
        .await
        .unwrap();
        let owner = person(&agent);
        assert_eq!(unreadable(&lake, &log, &owner).await.unwrap().len(), 1);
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
            ("c.a.keep", "yes"),
            ("c.a.name", "a"),
            ("c.b.keep", "yes"),
            ("c.b.name", "b2"),
            ("c.c.name", "c"),
            ("c.a.note", "n1"),
            ("missing", "d"),
        ] {
            sent.insert(name.into(), value.into());
        }
        sent.insert("question_id".into(), id.clone().into());
        sent.insert("token".into(), token(&id).into());
        // an answer on a table that is no longer the one shown is not stored
        fragment(&lake, &log, &owner, &sent).await.unwrap();
        assert_eq!(open_count(&lake, &log, &owner).await.unwrap(), 2);
        let mut read = serde_json::Map::new();
        read.insert("path".into(), ASK_PATH.into());
        let card = fragment(&lake, &log, &owner, &read).await.unwrap();
        sent.insert("shown".into(), field(&card, "shown").into());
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
        let mut value: Value = serde_json::from_str(decided[0]["value"].as_str().unwrap()).unwrap();
        assert_eq!(value["shown"].as_array().unwrap().len(), 3);
        value.as_object_mut().unwrap().remove("shown");
        assert_eq!(
            value,
            json!({ "drop": ["c"], "rename": { "b": "b2" }, "notes": { "a": "n1" }, "missing": "d" })
        );
    }

    /// A column a person saw and left as it was is not put before them
    /// again in full: not in the same table shown a second time, and
    /// not in another table that states the same about it. One they
    /// left out or remarked on is.
    #[tokio::test]
    async fn a_column_seen_and_left_as_it_was_is_not_shown_in_full_again() {
        let dir = tempfile::tempdir().unwrap();
        let lake = Lake::open(Config::directory(dir.path())).await.unwrap();
        let log = CallLog::none();
        let agent = Actor {
            kind: ActorKind::Agent,
            id: "a1".into(),
        };
        let stated = |table: &str| {
            format!(
                r#"CREATE TABLE s.{table} (a INTEGER, b VARCHAR, c DOUBLE);
                   COMMENT ON COLUMN s.{table}.a IS '{{"description": "d1", "reason": "r"}}';
                   COMMENT ON COLUMN s.{table}.b IS '{{"description": "d2", "reason": "r"}}';
                   COMMENT ON COLUMN s.{table}.c IS '{{"description": "d3", "reason": "r"}}';"#
            )
        };
        lake.call(
            agent.clone(),
            None,
            &format!(
                "CREATE SCHEMA s; {} {} \
                 INSERT INTO gloss.question (subjects, question, proposal) VALUES (['s.t'], 'q1', 's.t')",
                stated("t"),
                stated("u")
            ),
            Some("r1"),
        )
        .await
        .unwrap();
        let owner = person(&agent);
        let mut read = serde_json::Map::new();
        read.insert("path".into(), ASK_PATH.into());
        let seen = |html: &str| html.matches("data-seen=").count();
        let first = fragment(&lake, &log, &owner, &read).await.unwrap();
        assert_eq!(
            (first.matches("data-column=").count(), seen(&first)),
            (3, 0)
        );

        // the person keeps a and b, and leaves c out
        let mut sent = read.clone();
        for (name, value) in [("method", "POST"), ("c.a.keep", "yes"), ("c.b.keep", "yes")] {
            sent.insert(name.into(), value.into());
        }
        sent.insert("question_id".into(), field(&first, "question_id").into());
        sent.insert("token".into(), field(&first, "token").into());
        sent.insert("shown".into(), field(&first, "shown").into());
        fragment(&lake, &log, &owner, &sent).await.unwrap();

        // the same table again, and another that states the same
        lake.call(
            agent,
            None,
            "INSERT INTO gloss.question (subjects, question, proposal) VALUES \
               (['s.t'], 'q2', 's.t'), (['s.u'], 'q3', 's.u')",
            Some("r2"),
        )
        .await
        .unwrap();
        let again = fragment(&lake, &log, &owner, &read).await.unwrap();
        assert_eq!(
            (again.matches("data-column=").count(), seen(&again)),
            (6, 4)
        );
    }

    /// What a card showed is recognised whichever order its facts were
    /// read in; a different order of columns is a different table.
    #[test]
    fn the_same_content_is_the_same_whatever_order_its_keys_came_in() {
        let one = json!([{ "column": "a", "facts": { "description": "d", "unit": "u" } }, { "column": "b" }]);
        let other = json!([{ "facts": { "unit": "u", "description": "d" }, "column": "a" }, { "column": "b" }]);
        let turned = json!([{ "column": "b" }, { "column": "a", "facts": { "description": "d", "unit": "u" } }]);
        assert_eq!(stamp(&one), stamp(&other));
        assert_ne!(stamp(&one), stamp(&turned));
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
