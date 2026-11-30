//! What a fact, a measurement or a lineage edge is about: a dataset (a
//! schema of the lake), an object in it, or a column of an object.

use glossdb_engine::{LAKE, quote_name};
use glossdb_plan::Name;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Subject {
    pub schema: String,
    pub object: Option<String>,
    pub column: Option<String>,
}

impl Subject {
    pub fn schema(schema: &str) -> Subject {
        Subject {
            schema: schema.to_string(),
            object: None,
            column: None,
        }
    }

    pub fn object(schema: &str, object: &str) -> Subject {
        Subject {
            schema: schema.to_string(),
            object: Some(object.to_string()),
            column: None,
        }
    }

    pub fn column(schema: &str, object: &str, column: &str) -> Subject {
        Subject {
            schema: schema.to_string(),
            object: Some(object.to_string()),
            column: Some(column.to_string()),
        }
    }

    /// The object of a plan's name, where the name is in the lake.
    pub fn of(name: &Name) -> Option<Subject> {
        (name.catalog == LAKE).then(|| Subject::object(&name.schema, &name.object))
    }

    /// The subject without its column.
    pub fn whole(&self) -> Subject {
        Subject {
            column: None,
            ..self.clone()
        }
    }

    /// One column of this object.
    pub fn with_column(&self, column: &str) -> Subject {
        Subject {
            column: Some(column.to_string()),
            ..self.clone()
        }
    }

    /// The written form read back: one to three parts between dots. A
    /// part that holds a dot or a quote is written in double quotes.
    pub fn parse(written: &str) -> Option<Subject> {
        let mut parts: Vec<String> = Vec::new();
        let mut rest = written;
        loop {
            let (part, after) = if let Some(quoted) = rest.strip_prefix('"') {
                let mut part = String::new();
                let mut chars = quoted.char_indices();
                let end = loop {
                    let (i, c) = chars.next()?;
                    if c != '"' {
                        part.push(c);
                    } else if quoted[i + 1..].starts_with('"') {
                        part.push('"');
                        chars.next();
                    } else {
                        break i + 1;
                    }
                };
                (part, &quoted[end..])
            } else {
                let end = rest.find('.').unwrap_or(rest.len());
                (rest[..end].to_string(), &rest[end..])
            };
            if part.is_empty() {
                return None;
            }
            parts.push(part);
            match after.strip_prefix('.') {
                Some(more) => rest = more,
                None if after.is_empty() => break,
                None => return None,
            }
        }
        let mut parts = parts.into_iter();
        let subject = Subject {
            schema: parts.next()?,
            object: parts.next(),
            column: parts.next(),
        };
        parts.next().is_none().then_some(subject)
    }

    /// The object as a query reads it; none for a schema.
    pub fn from(&self) -> Option<String> {
        self.object
            .as_ref()
            .map(|object| format!("{LAKE}.{}.{}", quote_name(&self.schema), quote_name(object)))
    }
}

fn written(part: &str, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    if part.is_empty() || part.contains(['.', '"']) {
        write!(f, "{}", quote_name(part))
    } else {
        write!(f, "{part}")
    }
}

impl std::fmt::Display for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        written(&self.schema, f)?;
        for part in [&self.object, &self.column].into_iter().flatten() {
            write!(f, ".")?;
            written(part, f)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Subject;

    #[test]
    fn a_subject_reads_back_as_it_was_written() {
        for subject in [
            Subject::schema("s"),
            Subject::object("s", "t"),
            Subject::column("s", "t", "a"),
            Subject::column("s", "t.1", "a\"b"),
        ] {
            assert_eq!(Subject::parse(&subject.to_string()), Some(subject));
        }
        assert_eq!(Subject::column("s", "t.1", "a").to_string(), "s.\"t.1\".a");
        for not_one in ["", "s.", ".t", "s.t.a.b", "s.\"t", "s.\"t\"x"] {
            assert_eq!(Subject::parse(not_one), None, "{not_one}");
        }
    }
}
