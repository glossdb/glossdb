//! The card: a page of the server that a chat shows beside the
//! conversation (MCP Apps). A person answers the agent's open questions
//! in it. The card is one HTML file with its scripts inlined; what it
//! shows is HTML the server renders, fetched through tools that the card
//! calls and the model is not offered.

use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;

use serde_json::{Value, json};

use glossdb_core::Lake;

use crate::{form, proposal};

/// Where the card is read, and the type that makes a host show it.
pub const ASK_URI: &str = "ui://glossdb/ask.html";
pub const APP_MIME: &str = "text/html;profile=mcp-app";

/// The tool an agent calls, and the one a card calls. The card's tool
/// works as a route does: `path` names what is shown, `method` says
/// whether the card reads it (`GET`) or sends a form to it (`POST`).
pub const ASK: &str = "ask";
pub const CARD: &str = "card";
/// A card's path: the source or contract its questions are in, then what is shown, as `/<schema>/ask` is the page.
pub const ASK_PATH: &str = "ask";

/// The schema of a card's path `<schema>/ask`.
pub fn schema_of(path: &str) -> Option<&str> {
    path.strip_suffix(ASK_PATH)?
        .strip_suffix('/')
        .filter(|schema| !schema.is_empty())
}

/// The HTML the server renders for a card, by its template. A name that
/// ends in `.html` has every value escaped unless the template says
/// otherwise.
fn templates() -> &'static minijinja::Environment<'static> {
    static TEMPLATES: OnceLock<minijinja::Environment<'static>> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        let mut all = minijinja::Environment::new();
        all.add_template("ask.html", include_str!("../templates/ask.html"))
            .expect("the server's own template parses");
        all.add_template("contract.html", include_str!("../templates/contract.html"))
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
/// A question as the card names it: the schema it was asked in and its id there.
fn asked(schema: &str, id: &str) -> String {
    format!("{schema}\n{id}")
}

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
pub(crate) async fn rows(lake: &Lake, person: &str, sql: &str) -> Result<Vec<Value>, String> {
    // a card reads as anyone does; `person` is who its answers are stored for
    let _ = person;
    let mut results = lake
        .read(glossdb_engine::Caller::new(), sql)
        .await
        .map_err(|e| e.message)?;
    Ok(results
        .pop()
        .unwrap_or_default()
        .into_iter()
        .map(Value::Object)
        .collect())
}

/// The ids a person may meet in an agent's text, each with the question it stands for.
type Refs = Vec<(String, String)>;

async fn refs(lake: &Lake, person: &str, schema: &str) -> Result<Refs, String> {
    let asked = format!(
        "SELECT question_id, question FROM gloss._lib.rows({}, 'question')",
        quoted(schema)
    );
    let named = rows(lake, person, &asked).await?;
    Ok(named
        .iter()
        .filter_map(|row| {
            Some((
                text(row, "question_id")?.to_string(),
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

/// The questions of one source or contract, each with its decision, in the order they were asked.
fn questions_of(schema: &str, which: &str) -> String {
    format!(
        "SELECT q.schema_name, q.question_id, q.subjects, q.question, q.evidence, q.form, q.proposal, d.answer, d.note, \
         d.value \
         FROM gloss._lib.rows({0}, 'question') q LEFT JOIN gloss._lib.rows({0}, 'decision') d ON d.question_id = q.question_id \
         {which} ORDER BY q.snapshot_id, q.rowid",
        quoted(schema)
    )
}

const OPEN: &str = "WHERE d.question_id IS NULL";

/// One question as its template takes it.
fn view(
    row: &Value,
    refs: &Refs,
    problem: Option<&str>,
    table: Option<&proposal::Proposal>,
) -> Value {
    let id = text(row, "question_id").unwrap_or_default();
    let schema = text(row, "schema_name").unwrap_or_default();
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
        "schema": schema,
        "about": subjects.iter().take(4).collect::<Vec<_>>(),
        "more": subjects.len().saturating_sub(4),
        "question_html": prose(text(row, "question").unwrap_or_default(), refs),
        "evidence_html": text(row, "evidence").map(|e| prose(e, refs)),
        "answer": text(row, "answer"),
        "note": text(row, "note"),
        "token": token(&asked(schema, id)),
    })
}

/// Questions as the card shows them: open with a form, or answered.
/// `now` marks an answer given in this card.
async fn articles(
    lake: &Lake,
    person: &str,
    schema: &str,
    rows: &[Value],
    now: bool,
    problem: Option<&str>,
) -> Result<String, String> {
    let refs = refs(lake, person, schema).await?;
    let mut questions = Vec::new();
    for row in rows {
        // an open question shows its table as it stands now
        let table = match text(row, "proposal") {
            Some(table) if text(row, "answer").is_none() => {
                proposal::read(lake, person, table).await?
            }
            _ => None,
        };
        questions.push(view(row, &refs, problem, table.as_ref()));
    }
    render("ask.html", &json!({ "questions": questions, "now": now }))
}

/// The open questions of a source or contract, each with its form, and below them a contract as it stands.
/// A contract with no question open shows as the contract alone.
pub async fn questions(lake: &Lake, person: &str, schema: &str) -> Result<String, String> {
    let open = rows(lake, person, &questions_of(schema, OPEN)).await?;
    let contract = match contract(lake, person, schema).await? {
        Some(contract) => render("contract.html", &json!({ "c": contract }))?,
        None => String::new(),
    };
    if open.is_empty() && !contract.is_empty() {
        return Ok(contract);
    }
    Ok(articles(lake, person, schema, &open, false, None).await? + &contract)
}

/// What a card's form to accept a contract is signed for.
fn accepting(schema: &str) -> String {
    format!("accept\u{1f}{schema}")
}

/// A contract as it stands, for its owner. A source has no status: `None`.
pub async fn contract(lake: &Lake, person: &str, schema: &str) -> Result<Option<Value>, String> {
    let read = format!(
        "SELECT c.*, (SELECT count(*) FROM gloss.facts({0}) WHERE property = 'source' AND object_name = '') AS source \
         FROM gloss.contract({0}) c",
        quoted(schema)
    );
    let Some(mut row) = rows(lake, person, &read).await?.into_iter().next() else {
        return Ok(None);
    };
    if row["source"] != 0 {
        return Ok(None);
    }
    row["schema"] = schema.into();
    // the person by their name, as the interface named them
    row["accepted_name"] = text(&row, "accepted_by")
        .map(|by| by.strip_prefix("person:").unwrap_or(by).to_string())
        .into();
    row["token"] = token(&accepting(schema)).into();
    Ok(Some(row))
}

/// The owner accepts a contract: `status` `active` on the schema, beside what is stated there, under their name.
/// What is accepted is the contract's terms as they stand; the lake keeps who and when.
async fn accept(
    lake: &Lake,
    person: &str,
    schema: &str,
    arguments: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let sent = arguments.get("token").and_then(Value::as_str);
    if sent != Some(token(&accepting(schema)).as_str()) {
        return Err("this did not come from a card of this server".to_string());
    }
    // what is stated on the schema as it stands, and the status beside it
    let stated = format!(
        "INSERT INTO \"{}\"._gloss.schema_comment SELECT json_merge_patch(coalesce(json_group_object(property, value), '{{}}'), \
         '{{\"status\": \"active\"}}') FROM gloss.facts({}) WHERE object_name = ''",
        schema.replace('"', "\"\""),
        quoted(schema)
    );
    lake.write(person, "accepted in the card", &stated)
        .await
        .map_err(|e| e.message)?;
    let contract = contract(lake, person, schema).await?;
    render("contract.html", &json!({ "c": contract, "now": true }))
}

/// How many questions of a source or contract no person has answered.
pub async fn open_count(lake: &Lake, person: &str, schema: &str) -> Result<usize, String> {
    Ok(rows(lake, person, &questions_of(schema, OPEN)).await?.len())
}

/// A form of the card came back: the person's decision is stored, and
/// the question is shown as answered.
pub async fn answer(
    lake: &Lake,
    person: &str,
    schema: &str,
    arguments: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let field = |name: &str| {
        arguments
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let id = field("question_id");
    if id.is_empty() || field("token") != token(&asked(schema, id)) {
        return Err("this answer did not come from a card of this server".to_string());
    }
    let one = questions_of(schema, &format!("WHERE q.question_id = {}", quoted(id)));
    let before = rows(lake, person, &one).await?;
    let Some(row) = before.first() else {
        return Err("the lake holds no such question".to_string());
    };
    let note = Some(field("note").trim()).filter(|n| !n.is_empty());
    let table = match text(row, "proposal") {
        Some(table) => proposal::read(lake, person, table).await?,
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
                return articles(lake, person, schema, &before, false, problem).await;
            }
            let proposed = assumed || table.is_some();
            (if proposed { "corrected" } else { "answered" }, None)
        }
        // the table as proposed, or what the person changed in it
        (_, Some(table), _) => {
            // the table changed under the card: the person looks again
            if field("shown") != stamp(&table.shown()) {
                let problem = Some("The table changed since this card was shown. Look again.");
                return articles(lake, person, schema, &before, false, problem).await;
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
                return articles(lake, person, schema, &before, false, Some(&problem)).await;
            }
        },
    };
    if text(row, "answer").is_none() {
        let stored = format!(
            "INSERT INTO \"{}\"._gloss.decision (question_id, answer, note, value) VALUES ({}, {}, {}, {})",
            schema.replace('"', "\"\""),
            quoted(id),
            quoted(answer),
            note.map_or("NULL".to_string(), quoted),
            value.map_or("NULL".to_string(), |v| quoted(&v.to_string()))
        );
        lake.write(person, "answered in the card", &stored)
            .await
            .map_err(|e| e.message)?;
    }
    let after = rows(lake, person, &one).await?;
    articles(lake, person, schema, &after, true, None).await
}

/// The open questions the card cannot show as written, each with why:
/// what an agent is told when it puts them before a person.
pub async fn unreadable(lake: &Lake, person: &str, schema: &str) -> Result<Vec<String>, String> {
    let open = rows(lake, person, &questions_of(schema, OPEN)).await?;
    let mut problems = Vec::new();
    for row in &open {
        let id = text(row, "question_id").unwrap_or_default();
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
            if proposal::read(lake, person, table).await?.is_none() {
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
pub fn person(caller: &str) -> String {
    let name = caller.split_once(':').map_or(caller, |(_, name)| name);
    format!("person:{name}")
}

/// What a card asked for by its path.
pub async fn fragment(
    lake: &Lake,
    person: &str,
    arguments: &serde_json::Map<String, Value>,
) -> Result<String, String> {
    let argument = |name: &str| arguments.get(name).and_then(Value::as_str);
    match (
        argument("path").and_then(schema_of),
        argument("method").unwrap_or("GET"),
    ) {
        (Some(schema), "GET") => questions(lake, person, schema).await,
        (Some(schema), "POST") if argument("do") == Some("accept") => {
            accept(lake, person, schema, arguments).await
        }
        (Some(schema), "POST") => answer(lake, person, schema, arguments).await,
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
