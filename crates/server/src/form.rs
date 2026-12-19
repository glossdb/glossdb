//! The form of a question: the fields a person fills in, described as
//! MCP describes the form of an elicitation, a flat JSON Schema of
//! strings, numbers, yes/no and choices. A field's `default` is what the
//! agent would assume.

use rmcp::model::ElicitationSchema;
use serde_json::{Map, Value, json};

enum Kind {
    Text {
        input: &'static str,
        max_length: Option<u64>,
    },
    Number {
        integer: bool,
        min: Option<f64>,
        max: Option<f64>,
    },
    YesNo,
    /// One of these, each a value and what it is called.
    Choice(Vec<(String, String)>),
    Many(Vec<(String, String)>),
}

struct Field {
    name: String,
    title: String,
    description: Option<String>,
    required: bool,
    kind: Kind,
    default: Option<Value>,
}

/// How an answer stands to what the agent assumed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    /// Every assumed value was kept and nothing was added.
    AsAssumed,
    /// An assumed value was changed.
    Changed,
    /// Nothing assumed was changed, and the person said more.
    Beyond,
}

pub struct Form {
    fields: Vec<Field>,
}

fn options(of: &Value) -> Vec<(String, String)> {
    let plain = |values: &Value, names: Option<&Value>| -> Vec<(String, String)> {
        values
            .as_array()
            .map(|all| {
                all.iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        let value = v.as_str()?.to_string();
                        let title = names
                            .and_then(|n| n.get(i))
                            .and_then(Value::as_str)
                            .unwrap_or(&value)
                            .to_string();
                        Some((value, title))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    if let Some(values) = of.get("enum") {
        return plain(values, of.get("enumNames"));
    }
    of.get("oneOf")
        .or_else(|| of.get("anyOf"))
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter_map(|o| {
                    let value = o.get("const")?.as_str()?.to_string();
                    let title = o.get("title").and_then(Value::as_str).unwrap_or(&value);
                    Some((value.clone(), title.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn kind(of: &Value) -> Kind {
    match of.get("type").and_then(Value::as_str) {
        Some("boolean") => Kind::YesNo,
        Some("array") => Kind::Many(of.get("items").map(options).unwrap_or_default()),
        Some(number @ ("number" | "integer")) => Kind::Number {
            integer: number == "integer",
            min: of.get("minimum").and_then(Value::as_f64),
            max: of.get("maximum").and_then(Value::as_f64),
        },
        _ if of.get("enum").is_some() || of.get("oneOf").is_some() => Kind::Choice(options(of)),
        _ => Kind::Text {
            input: match of.get("format").and_then(Value::as_str) {
                Some("date") => "date",
                Some("date-time") => "datetime-local",
                Some("email") => "email",
                Some("uri") => "url",
                _ => "text",
            },
            max_length: of.get("maxLength").and_then(Value::as_u64),
        },
    }
}

/// The form an agent wrote, or what is wrong with it.
pub fn parse(written: &Value) -> Result<Form, String> {
    let Value::Object(mut schema) = written.clone() else {
        return Err("`form` is not a JSON object".to_string());
    };
    schema
        .entry("type")
        .or_insert_with(|| Value::String("object".into()));
    ElicitationSchema::from_json_schema(schema.clone()).map_err(|e| {
        format!(
            "`form` is not a valid MCP elicitation schema ({e}). The format is \
             {{\"properties\": {{\"<field>\": {{\"type\": \"string\" | \"number\" | \"integer\" | \
             \"boolean\", \"title\": …, \"description\": …, \"default\": …}}}}, \"required\": [...]}}. \
             A single choice is a string with `enum`. A multiple choice is an array whose `items` have `enum`."
        )
    })?;
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|all| all.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let fields = schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|properties| {
            properties
                .iter()
                .map(|(name, of)| Field {
                    name: name.clone(),
                    title: of
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(name)
                        .to_string(),
                    description: of
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    required: required.contains(&name.as_str()),
                    kind: kind(of),
                    default: of.get("default").filter(|d| !d.is_null()).cloned(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Form { fields })
}

impl Field {
    /// A value of this field as a person reads it.
    fn shown(&self, value: &Value) -> String {
        let called = |value: &str| match &self.kind {
            Kind::Choice(options) | Kind::Many(options) => options
                .iter()
                .find(|(v, _)| v == value)
                .map_or(value.to_string(), |(_, title)| title.clone()),
            _ => value.to_string(),
        };
        match value {
            Value::String(text) => called(text),
            Value::Bool(true) => "Yes".to_string(),
            Value::Bool(false) => "No".to_string(),
            Value::Array(all) => all
                .iter()
                .filter_map(Value::as_str)
                .map(called)
                .collect::<Vec<_>>()
                .join(", "),
            other => other.to_string(),
        }
    }

    /// What the form sent for this field, as a value of its type; none
    /// where the person left it empty.
    fn read(&self, sent: &Map<String, Value>) -> Result<Option<Value>, String> {
        let text = |key: String| {
            sent.get(&key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
        };
        let known = |options: &[(String, String)], value: &str| {
            options
                .iter()
                .any(|(v, _)| v == value)
                .then_some(())
                .ok_or_else(|| format!("{}: `{value}` is not one of the choices", self.title))
        };
        let value = match &self.kind {
            // a box ticked, or the button of a yes/no that stands alone
            Kind::YesNo => Some(Value::Bool(
                text(format!("f.{}", self.name)).is_some_and(|sent| sent != "false"),
            )),
            Kind::Many(options) => {
                let ticked: Vec<String> = text(format!("f.{}[]", self.name))
                    .and_then(|list| serde_json::from_str(list).ok())
                    .unwrap_or_default();
                for value in &ticked {
                    known(options, value)?;
                }
                (!ticked.is_empty()).then(|| json!(ticked))
            }
            Kind::Choice(options) => match text(format!("f.{}", self.name)) {
                Some(value) => {
                    known(options, value)?;
                    Some(json!(value))
                }
                None => None,
            },
            Kind::Number { integer, min, max } => match text(format!("f.{}", self.name)) {
                Some(written) => {
                    let number: f64 = written
                        .parse()
                        .map_err(|_| format!("{}: `{written}` is not a number", self.title))?;
                    if min.is_some_and(|m| number < m) || max.is_some_and(|m| number > m) {
                        return Err(format!(
                            "{}: {written} is outside the allowed range",
                            self.title
                        ));
                    }
                    if *integer {
                        if number.fract() != 0.0 {
                            return Err(format!("{}: {written} is not a whole number", self.title));
                        }
                        #[expect(clippy::cast_possible_truncation, reason = "a whole number")]
                        Some(json!(number as i64))
                    } else {
                        Some(json!(number))
                    }
                }
                None => None,
            },
            Kind::Text { .. } => text(format!("f.{}", self.name)).map(|t| json!(t)),
        };
        if value.is_none() && self.required {
            return Err(format!("{}: a value is required", self.title));
        }
        Ok(value)
    }
}

impl Form {
    /// Whether the agent assumed a value for any field.
    pub fn assumes(&self) -> bool {
        self.fields.iter().any(|f| f.default.is_some())
    }

    /// The one choice or yes/no a form consists of, where it is nothing
    /// else: a question a person answers with one click.
    pub fn pick(&self) -> Option<Value> {
        let [field] = self.fields.as_slice() else {
            return None;
        };
        let yes_no = [
            ("true".to_string(), "Yes".to_string()),
            ("false".to_string(), "No".to_string()),
        ];
        let assumed_text = match &field.default {
            Some(Value::Bool(b)) => Some(b.to_string()),
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        };
        let assumed = assumed_text.as_deref();
        let options = match &field.kind {
            Kind::Choice(options) => options.as_slice(),
            Kind::YesNo => yes_no.as_slice(),
            _ => return None,
        };
        let options: Vec<Value> = options
            .iter()
            .map(|(value, title)| {
                json!({ "value": value, "title": title, "chosen": assumed == Some(value.as_str()) })
            })
            .collect();
        Some(json!({ "name": field.name, "options": options }))
    }

    /// The fields as the card's template takes them.
    pub fn view(&self) -> Value {
        self.fields
            .iter()
            .map(|f| {
                let default = f.default.as_ref();
                let chosen = |value: &str| match default {
                    Some(Value::String(d)) => d == value,
                    Some(Value::Array(all)) => all.iter().any(|d| d.as_str() == Some(value)),
                    _ => false,
                };
                let listed = |options: &[(String, String)]| -> Vec<Value> {
                    options
                        .iter()
                        .map(|(value, title)| {
                            json!({ "value": value, "title": title, "chosen": chosen(value) })
                        })
                        .collect()
                };
                let mut field = json!({
                    "name": f.name,
                    "title": f.title,
                    "description": f.description,
                    "required": f.required,
                    "assumed": default.map(|d| f.shown(d)),
                    "value": match default {
                        Some(Value::String(d)) => d.clone(),
                        Some(other) => other.to_string(),
                        None => String::new(),
                    },
                });
                match &f.kind {
                    Kind::Choice(options) => {
                        field["kind"] = json!("choice");
                        field["options"] = json!(listed(options));
                    }
                    Kind::Many(options) => {
                        field["kind"] = json!("many");
                        field["options"] = json!(listed(options));
                    }
                    Kind::YesNo => field["kind"] = json!("yesno"),
                    Kind::Number { integer, min, max } => {
                        field["kind"] = json!("input");
                        field["input"] = json!("number");
                        field["min"] = json!(min);
                        field["max"] = json!(max);
                        field["step"] = json!(if *integer { "1" } else { "any" });
                    }
                    Kind::Text { input, max_length } => {
                        field["kind"] = json!("input");
                        field["input"] = json!(input);
                        field["maxlength"] = json!(max_length);
                    }
                }
                field
            })
            .collect()
    }

    /// What the form sent, as the fields' values, and how it stands to
    /// what the agent assumed.
    pub fn read(&self, sent: &Map<String, Value>) -> Result<(Value, Stands), String> {
        let mut values = Map::new();
        let (mut kept, mut added) = (true, false);
        for field in &self.fields {
            let value = field.read(sent)?;
            match &field.default {
                Some(_) => kept &= value == field.default,
                // a box left unticked says nothing
                None => added |= value.as_ref().is_some_and(|v| *v != Value::Bool(false)),
            }
            if let Some(value) = value {
                values.insert(field.name.clone(), value);
            }
        }
        let stands = match (self.assumes(), kept, added) {
            (true, false, _) => Stands::Changed,
            (true, true, false) => Stands::AsAssumed,
            _ => Stands::Beyond,
        };
        Ok((Value::Object(values), stands))
    }

    /// A stored answer as a person reads it: each field with its value.
    pub fn given(&self, value: &Value) -> Value {
        self.fields
            .iter()
            .filter_map(|f| {
                let given = value.get(&f.name)?;
                Some(json!({ "title": f.title, "value": f.shown(given) }))
            })
            .collect()
    }
}
