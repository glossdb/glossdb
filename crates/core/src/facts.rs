//! Stated facts: what a call changed in the lake's comments, checked and
//! written to the ledger; and the rows a caller wrote there, stamped.

use std::collections::{BTreeMap, BTreeSet};

use glossdb_engine::{LAKE, Session, quote_name, quote_text};
use serde_json::{Map, Value};

use crate::actor::{Actor, ActorKind};
use crate::catalog::{self, Object};
use crate::ledger::{DECISION, LEDGER, NAMED, Named, REASON, STAMPED};
use crate::refusal::{Refusal, refused};
use crate::subject::Subject;

/// One fact a call changed: stated anew, or withdrawn, with the reason
/// its comment gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Stated {
    pub subject: Subject,
    pub key: String,
    pub value: Option<Value>,
    pub reason: Option<String>,
    pub decision: Option<String>,
}

/// Whether a comment's key is one of its own and no property.
fn reserved(key: &str) -> bool {
    key == REASON || key == DECISION
}

/// A comment's facts: its keys and values where it is a JSON object.
pub fn facts(comment: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str(comment) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    }
}

/// The comments a call lost by replacing a table or a view, put back: a
/// replaced object is a new one, and the engine gives it no comment. A
/// comment on the object, or on a column the new object still has,
/// carries over unless the call wrote one itself. A comment the call
/// removed from an object it did not replace stays removed.
pub fn carry_over(
    session: &Session,
    before: &BTreeMap<Subject, String>,
    made: &BTreeMap<Subject, Object>,
) -> Result<usize, Refusal> {
    let now = catalog::objects(session)?;
    let after = catalog::comments(session)?;
    let mut carried = 0;
    for (subject, comment) in before {
        if after.contains_key(subject) {
            continue;
        }
        let object = subject.whole();
        let (Some(was), Some(is), Some(from)) =
            (made.get(&object), now.get(&object), object.from())
        else {
            continue;
        };
        if was.id == is.id {
            continue;
        }
        let target = match &subject.column {
            None => format!("{} {from}", if is.view { "VIEW" } else { "TABLE" }),
            Some(column) => {
                if !catalog::columns(session, &object)?
                    .iter()
                    .any(|c| c.name == *column)
                {
                    continue;
                }
                format!("COLUMN {from}.{}", quote_name(column))
            }
        };
        session.run(&format!("COMMENT ON {target} IS {}", quote_text(comment)))?;
        carried += 1;
    }
    Ok(carried)
}

/// The declared properties and their shapes, as the open transaction
/// sees them: a property declared earlier in the call counts.
fn properties(session: &Session) -> Result<BTreeMap<String, Option<String>>, Refusal> {
    Ok(session
        .texts(
            &format!("SELECT name, shape FROM {LAKE}.{LEDGER}.property"),
            &[],
        )?
        .into_iter()
        .filter_map(|row| match row.as_slice() {
            [Some(name), shape] => Some((name.clone(), shape.clone())),
            _ => None,
        })
        .collect())
}

/// A comment's reason: the text under `reason`, where it says something.
fn reason_of(facts: &Map<String, Value>) -> Option<String> {
    facts
        .get(REASON)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string)
}

/// One changed key of one comment, checked: a declared property, its
/// value in the property's shape.
fn checked(
    session: &Session,
    declared: &BTreeMap<String, Option<String>>,
    subject: &Subject,
    key: &str,
    value: &Value,
) -> Result<(), Refusal> {
    let Some(shape) = declared.get(key) else {
        let names: Vec<&str> = declared.keys().map(String::as_str).collect();
        return Err(refused(
            "undeclared_property",
            format!(
                "the comment on {subject} carries the key `{key}`, which is not a declared \
                 property (declared: {}). Declare it first, in this call or before: \
                 INSERT INTO gloss.property (name, shape, description) VALUES ('{key}', '<shape>', \
                 '<what it states>'); \
                 a shape is written as DuckDB writes a structure, for example '\"VARCHAR\"' or \
                 '{{\"<field>\":\"DOUBLE\"}}', or NULL for any value.",
                names.join(", ")
            ),
        ));
    };
    let Some(shape) = shape else {
        return Ok(());
    };
    session
        .texts(
            "SELECT json_transform_strict($value::JSON, $shape)",
            &[("value", &value.to_string()), ("shape", shape)],
        )
        .map(|_| ())
        .map_err(|e| {
            refused(
                "wrong_shape",
                format!(
                    "`{key}` on {subject} does not fit its shape {shape}: {e}. \
                     The shape is in gloss.property."
                ),
            )
        })
}

/// The decisions a comment names under `decision`: one id for all its
/// facts, or an object that names one per property.
#[derive(Debug, Default, PartialEq)]
struct Decisions {
    all: Option<String>,
    by_key: BTreeMap<String, String>,
}

impl Decisions {
    fn of(&self, key: &str) -> Option<&String> {
        self.by_key.get(key).or(self.all.as_ref())
    }
}

/// What a comment's `decision` says, unchecked: none where it has no
/// such key or the key holds something else.
fn decisions(facts: &Map<String, Value>) -> Option<Decisions> {
    match facts.get(DECISION) {
        None => Some(Decisions::default()),
        Some(Value::String(id)) => Some(Decisions {
            all: Some(id.clone()),
            by_key: BTreeMap::new(),
        }),
        Some(Value::Object(by)) => by
            .iter()
            .map(|(key, id)| Some((key.clone(), id.as_str()?.to_string())))
            .collect::<Option<BTreeMap<_, _>>>()
            .map(|by_key| Decisions { all: None, by_key }),
        Some(_) => None,
    }
}

/// The decisions a comment names, each a row of `gloss.decision`.
fn decisions_of(
    session: &Session,
    subject: &Subject,
    facts: &Map<String, Value>,
) -> Result<Decisions, Refusal> {
    let Some(named) = decisions(facts) else {
        return Err(refused(
            "decision_not_one_id",
            format!(
                "the comment on {subject} carries `{DECISION}` as {}. It holds the id of the                  decision that settles the facts this statement changes, as text; or, where its                  facts rest on different decisions, an object with one id per property:                  {{\"<property>\": \"<id>\"}}.",
                facts.get(DECISION).unwrap_or(&Value::Null)
            ),
        ));
    };
    for id in named.all.iter().chain(named.by_key.values()) {
        let known = session.texts(
            &format!("SELECT 1 FROM {LAKE}.{LEDGER}.decision WHERE id = $id"),
            &[("id", id)],
        )?;
        if known.is_empty() {
            return Err(refused(
                "unknown_decision",
                format!(
                    "the comment on {subject} names the decision \"{id}\", and gloss.decision                      holds no row with that id. `decision` is the id of the person's decision                      these facts rest on (SELECT id, question_id, answer FROM gloss.decision);                      leave the key out where there is none."
                ),
            ));
        }
    }
    Ok(named)
}

/// Refuses a change to a fact that is a person's: stated by one, or
/// resting on a person's decision. A change that itself names a
/// decision carries a person's word and passes.
fn stated_by_a_person(session: &Session, change: &Stated) -> Result<(), Refusal> {
    if change.decision.is_some() {
        return Ok(());
    }
    let last = session.texts(
        &format!(
            "SELECT CASE WHEN decision_id IS NOT NULL THEN 'person' ELSE actor_kind END, \
                    coalesce('decision ' || decision_id, actor) FROM {LAKE}.{LEDGER}.statement \
             WHERE subject = $subject AND key = $key AND value IS NOT NULL \
             ORDER BY stated_at DESC LIMIT 1"
        ),
        &[
            ("subject", &change.subject.to_string()),
            ("key", &change.key),
        ],
    )?;
    match last.first().map(Vec::as_slice) {
        Some([Some(kind), who]) if kind == ActorKind::Person.as_str() => Err(refused(
            "stated_by_a_person",
            format!(
                "`{}` on {} is a person's ({}). An agent does not replace it: put the question \
                 to them (INSERT INTO gloss.question) and leave the comment as it is. Where a \
                 person has decided since, name that decision in the comment under `decision`.",
                change.key,
                change.subject,
                who.as_deref().unwrap_or("unnamed")
            ),
        )),
        _ => Ok(()),
    }
}

/// The facts one changed comment states or withdraws, checked.
fn of_comment(
    session: &Session,
    declared: &BTreeMap<String, Option<String>>,
    subject: &Subject,
    old: &Map<String, Value>,
    comment: &str,
    out: &mut Vec<Stated>,
) -> Result<(), Refusal> {
    let Some(new) = facts(comment) else {
        return Err(refused(
            "comment_not_facts",
            format!(
                "the comment on {subject} is not a JSON object. A comment holds stated facts \
                 by key: '{{\"<property>\": <value>}}'. Write it that way and send the call \
                 again."
            ),
        ));
    };
    let reason = reason_of(&new);
    let decision = decisions_of(session, subject, &new)?;
    let before = decisions(old).unwrap_or_default();
    let from = out.len();
    for (key, value) in new.iter().filter(|(k, _)| !reserved(k)) {
        // a fact that names a decision it did not name before is stated
        // again: a value a person confirmed is a statement too
        let decided_anew = decision.of(key).is_some() && decision.of(key) != before.of(key);
        if old.get(key) == Some(value) && !decided_anew {
            continue;
        }
        checked(session, declared, subject, key, value)?;
        out.push(Stated {
            subject: subject.clone(),
            key: key.clone(),
            value: Some(value.clone()),
            reason: reason.clone(),
            decision: decision.of(key).cloned(),
        });
    }
    for key in old.keys().filter(|k| !reserved(k) && !new.contains_key(*k)) {
        out.push(Stated {
            subject: subject.clone(),
            key: key.clone(),
            value: None,
            reason: reason.clone(),
            decision: decision.of(key).cloned(),
        });
    }
    if out.len() > from && reason.is_none() {
        return Err(refused(
            "no_reason_on_comment",
            format!(
                "the comment on {subject} states facts and gives no reason. Add the key \
                 `reason` to it: one sentence on why these facts are so, or where they come \
                 from: '{{\"<property>\": <value>, \"reason\": \"<why>\"}}'. It is kept with \
                 each fact."
            ),
        ));
    }
    Ok(())
}

/// What the call changed in the comments, checked: each changed comment
/// is a JSON object, each changed key a declared property, each value in
/// its shape, and an agent replaces nothing a person stated.
pub fn changes(
    session: &Session,
    actor: &Actor,
    before: &BTreeMap<Subject, String>,
    after: &BTreeMap<Subject, String>,
) -> Result<Vec<Stated>, Refusal> {
    let declared = properties(session)?;
    let mut out = Vec::new();
    for (subject, comment) in after {
        if before.get(subject) == Some(comment) {
            continue;
        }
        let old = before
            .get(subject)
            .and_then(|c| facts(c))
            .unwrap_or_default();
        of_comment(session, &declared, subject, &old, comment, &mut out)?;
    }
    // a comment that is gone: its facts are withdrawn
    for (subject, comment) in before {
        if after.contains_key(subject) {
            continue;
        }
        for key in facts(comment)
            .unwrap_or_default()
            .keys()
            .filter(|k| !reserved(k))
        {
            out.push(Stated {
                subject: subject.clone(),
                key: key.clone(),
                value: None,
                reason: None,
                decision: None,
            });
        }
    }
    if actor.kind == ActorKind::Agent {
        for change in &out {
            stated_by_a_person(session, change)?;
        }
    }
    Ok(out)
}

/// The changes as rows of the ledger, each with its comment's reason; a
/// fact withdrawn with its comment takes the call's.
pub fn record(
    session: &Session,
    actor: &Actor,
    call_reason: &str,
    changes: &[Stated],
) -> Result<(), Refusal> {
    let text = |value: Option<&str>| value.map_or("NULL".to_string(), quote_text);
    for change in changes {
        let value = change.value.as_ref().map(Value::to_string);
        let subject = &change.subject;
        session.run(&format!(
            "INSERT INTO {LAKE}.{LEDGER}.statement VALUES (uuid()::VARCHAR, {}, {}, {}, {}, {}, \
             {}, {}, {}, {}, {}, now())",
            quote_text(&subject.to_string()),
            quote_text(&subject.schema),
            text(subject.object.as_deref()),
            text(subject.column.as_deref()),
            quote_text(&change.key),
            text(value.as_deref()),
            quote_text(change.reason.as_deref().unwrap_or(call_reason)),
            text(change.decision.as_deref()),
            quote_text(actor.kind.as_str()),
            quote_text(&actor.id),
        ))?;
    }
    Ok(())
}

/// The rows a caller wrote without saying who and when, stamped: an id
/// where the table has one, the caller, the time, and for an approval
/// the snapshot the caller saw.
pub fn stamp(session: &Session, actor: &Actor, seen: Option<i64>) -> Result<(), Refusal> {
    for (table, has_id, has_snapshot) in STAMPED {
        let mut set = String::from("actor_kind = $kind, actor = $actor, stated_at = now()");
        if *has_id {
            set.push_str(", id = coalesce(id, uuid()::VARCHAR)");
        }
        if *has_snapshot && let Some(seen) = seen {
            set.push_str(&format!(", snapshot_id = coalesce(snapshot_id, {seen})"));
        }
        session.texts(
            &format!("UPDATE {LAKE}.{LEDGER}.{table} SET {set} WHERE stated_at IS NULL"),
            &[("kind", actor.kind.as_str()), ("actor", &actor.id)],
        )?;
    }
    Ok(())
}

/// One subject a caller wrote, as the catalog spells it and in the one
/// written form.
fn spelled(session: &Session, table: &str, column: &str, name: &str) -> Result<Subject, Refusal> {
    let Some(subject) = Subject::parse(name) else {
        return Err(refused(
            "not_a_name",
            format!(
                "gloss.{table} names `{name}` under `{column}`, which does not read as a name. \
                 A name is `<schema>`, `<schema>.<table>` or `<schema>.<table>.<column>`; a \
                 part that holds a dot is written in double quotes."
            ),
        ));
    };
    Ok(catalog::spelled_subject(session, &subject)?)
}

/// The names in the rows this call wrote, each as the catalog spells it
/// and in the one written form: a row names its table as a statement
/// would, in any case and with or without quotes, and is kept under the
/// one name every read joins on.
pub fn spell(session: &Session, written: &BTreeSet<Subject>) -> Result<(), Refusal> {
    for (table, columns) in NAMED {
        if !written.contains(&Subject::object(LEDGER, table)) {
            continue;
        }
        let read: Vec<String> = columns
            .iter()
            .map(|(column, _)| format!("to_json({column})::VARCHAR"))
            .collect();
        let rows = session.texts(
            &format!(
                "SELECT DISTINCT {} FROM {LAKE}.{LEDGER}.{table} WHERE stated_at IS NULL",
                read.join(", ")
            ),
            &[],
        )?;
        for row in rows {
            let old: Vec<Value> = row
                .iter()
                .map(|cell| {
                    cell.as_deref()
                        .and_then(|json| serde_json::from_str(json).ok())
                        .unwrap_or(Value::Null)
                })
                .collect();
            let mut new = old.clone();
            let mut subjects: Vec<Option<Subject>> = vec![None; columns.len()];
            for (i, (column, named)) in columns.iter().enumerate() {
                let one = |name: &Value| -> Result<Value, Refusal> {
                    match name.as_str() {
                        Some(name) => Ok(spelled(session, table, column, name)?.to_string().into()),
                        None => Ok(name.clone()),
                    }
                };
                new[i] = match (named, &old[i]) {
                    (Named::One, Value::String(name)) => {
                        let subject = spelled(session, table, column, name)?;
                        let written = subject.to_string();
                        subjects[i] = Some(subject);
                        written.into()
                    }
                    (Named::Many, Value::Array(names)) => {
                        names.iter().map(one).collect::<Result<Vec<_>, _>>()?.into()
                    }
                    (Named::ColumnsOf(of), Value::Array(names)) => match &subjects[*of] {
                        Some(object) if object.object.is_some() && object.column.is_none() => names
                            .iter()
                            .map(|name| match name.as_str() {
                                Some(name) => Ok(catalog::spelled_subject(
                                    session,
                                    &object.with_column(name),
                                )?
                                .column
                                .into()),
                                None => Ok(name.clone()),
                            })
                            .collect::<Result<Vec<Value>, Refusal>>()?
                            .into(),
                        _ => continue,
                    },
                    _ => continue,
                };
            }
            if new == old {
                continue;
            }
            let (mut set, mut same) = (Vec::new(), Vec::new());
            for (i, (column, named)) in columns.iter().enumerate() {
                let shape = match named {
                    Named::One => "\"VARCHAR\"",
                    Named::Many | Named::ColumnsOf(_) => "[\"VARCHAR\"]",
                };
                set.push(format!(
                    "{column} = from_json({}, '{shape}')",
                    quote_text(&new[i].to_string())
                ));
                same.push(format!(
                    "to_json({column})::VARCHAR IS NOT DISTINCT FROM {}",
                    row[i].as_deref().map_or("NULL".to_string(), quote_text)
                ));
            }
            session.run(&format!(
                "UPDATE {LAKE}.{LEDGER}.{table} SET {} WHERE stated_at IS NULL AND {}",
                set.join(", "),
                same.join(" AND ")
            ))?;
        }
    }
    Ok(())
}

/// The relationships as the call leaves them: one that names a decision
/// names a row of `gloss.decision`, and an agent's row replaces none
/// that is a person's, stated by one or resting on a person's decision.
pub fn relationships(session: &Session) -> Result<(), Refusal> {
    let unknown = session.texts(
        &format!(
            "SELECT r.from_table, r.decision_id FROM {LAKE}.{LEDGER}.relationship r \
             WHERE r.decision_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM \
             {LAKE}.{LEDGER}.decision d WHERE d.id = r.decision_id) ORDER BY 1, 2 LIMIT 1"
        ),
        &[],
    )?;
    if let Some([Some(table), Some(id)]) = unknown.first().map(Vec::as_slice) {
        return Err(refused(
            "unknown_decision",
            format!(
                "a relationship of {table} names the decision \"{id}\", and gloss.decision holds \
                 no row with that id. `decision_id` is the id of the person's decision the \
                 relationship rests on (SELECT id, question_id, answer FROM gloss.decision); \
                 leave it out where there is none."
            ),
        ));
    }
    let replaced = session.texts(
        &format!(
            "SELECT from_table, from_columns::VARCHAR, who FROM (\
               SELECT from_table, from_columns, actor_kind, decision_id, \
                      lag(actor_kind = '{person}' OR decision_id IS NOT NULL) OVER w AS persons, \
                      lag(coalesce('decision ' || decision_id, actor)) OVER w AS who \
               FROM {LAKE}.{LEDGER}.relationship \
               WINDOW w AS (PARTITION BY from_table, from_columns ORDER BY stated_at)) \
             WHERE persons AND actor_kind = '{agent}' AND decision_id IS NULL ORDER BY 1, 2 LIMIT 1",
            person = ActorKind::Person.as_str(),
            agent = ActorKind::Agent.as_str(),
        ),
        &[],
    )?;
    if let Some([Some(table), Some(columns), who]) = replaced.first().map(Vec::as_slice) {
        return Err(refused(
            "stated_by_a_person",
            format!(
                "the relationship of {table} on {columns} is a person's ({}). An agent does not \
                 replace it: put the question to them (INSERT INTO gloss.question) and leave \
                 the relationship as it is. Where a person has decided since, name that \
                 decision in the row under `decision_id`.",
                who.as_deref().unwrap_or("unnamed")
            ),
        ));
    }
    Ok(())
}

/// The declared properties and sources as the call leaves them: each
/// name once, and no property named like a comment's own key.
pub fn declared_once(session: &Session) -> Result<(), Refusal> {
    let first = |sql: &str| -> Result<Option<String>, Refusal> { Ok(session.text(sql, &[])?) };
    for (table, code) in [
        ("property", "property_declared_twice"),
        ("source", "source_declared_twice"),
    ] {
        let twice = first(&format!(
            "SELECT name FROM {LAKE}.{LEDGER}.{table} GROUP BY name HAVING count(*) > 1 \
             ORDER BY name LIMIT 1"
        ))?;
        if let Some(name) = twice {
            return Err(refused(
                code,
                format!(
                    "the {table} `{name}` is declared already. Read it (SELECT * FROM \
                     gloss.{table} WHERE name = '{name}') and use it, or change it with \
                     UPDATE gloss.{table}."
                ),
            ));
        }
    }
    let unshaped = session.texts(
        &format!(
            "SELECT name, shape FROM {LAKE}.{LEDGER}.property WHERE shape IS NOT NULL \
             AND NOT json_valid(shape) ORDER BY name LIMIT 1"
        ),
        &[],
    )?;
    if let Some([Some(name), Some(shape)]) = unshaped.first().map(Vec::as_slice) {
        return Err(refused(
            "shape_not_json",
            format!(
                "the shape of the property `{name}` is `{shape}`, which is not JSON. A shape is \
                 written as DuckDB writes a structure in JSON: one value as '\"{shape}\"' with \
                 its double quotes, a structure as '{{\"<field>\":\"DOUBLE\"}}', a list as \
                 '[\"VARCHAR\"]', or NULL for any value."
            ),
        ));
    }
    let reserved = first(&format!(
        "SELECT name FROM {LAKE}.{LEDGER}.property WHERE name IN ('{REASON}', '{DECISION}')"
    ))?;
    if let Some(name) = reserved {
        return Err(refused(
            "reserved_property",
            format!(
                "`{name}` is a key of every comment (`{REASON}`: why its facts are so; \
                 `{DECISION}`: the person's decision they rest on). It is not declared as a \
                 property."
            ),
        ));
    }
    Ok(())
}
