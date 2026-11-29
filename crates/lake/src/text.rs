//! A call's text: its statements, and what kind each is by its first
//! words. No parser of ours: the engine parses what runs.

/// A statement's text after the comments it opens with.
pub fn after_comments(statement: &str) -> &str {
    let mut rest = statement.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after
                .split_once('\n')
                .map(|(_, r)| r)
                .unwrap_or("")
                .trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after
                .split_once("*/")
                .map(|(_, r)| r)
                .unwrap_or("")
                .trim_start();
        } else {
            return rest;
        }
    }
}

/// A statement's words, uppercased, in order; a leading parenthesis
/// reads as a `SELECT`.
pub fn words(statement: &str) -> Vec<String> {
    let rest = after_comments(statement);
    let mut out: Vec<String> = Vec::new();
    if rest.starts_with('(') {
        out.push("SELECT".to_string());
    }
    out.extend(
        rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|w| !w.is_empty())
            .map(str::to_ascii_uppercase),
    );
    out
}

/// Whether one statement answers rows and changes nothing.
pub fn is_read(statement: &str) -> bool {
    matches!(
        words(statement).first().map(String::as_str),
        Some(
            "SELECT"
                | "WITH"
                | "FROM"
                | "VALUES"
                | "TABLE"
                | "DESCRIBE"
                | "SHOW"
                | "SUMMARIZE"
                | "PIVOT"
                | "UNPIVOT"
                | "EXPLAIN"
        )
    )
}

/// `USE <schema>`: moves the statements after it, changes nothing.
pub fn is_use(statement: &str) -> bool {
    words(statement).first().map(String::as_str) == Some("USE")
}

/// Statements split on `;` outside quotes, dollar quotes (`$$` and
/// tagged, `$tag$`) and line comments. A piece of comments alone is no
/// statement.
pub fn split_statements(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut in_single = false;
    let mut in_double = false;
    // the tag of the dollar quote open, `""` for `$$`
    let mut dollar: Option<String> = None;
    let mut in_line_comment = false;
    // a dollar quote opening or closing at `i`: its tag, and its length
    let delimiter = |i: usize| -> Option<(String, usize)> {
        if chars.get(i) != Some(&'$') {
            return None;
        }
        let mut j = i + 1;
        while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        (chars.get(j) == Some(&'$')).then(|| (chars[i + 1..j].iter().collect(), j + 1 - i))
    };
    while i < chars.len() {
        let c = chars[i];
        if in_line_comment {
            current.push(c);
            if c == '\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        let in_dollar = dollar.is_some();
        if !in_single && !in_double && !in_dollar && c == '-' && chars.get(i + 1) == Some(&'-') {
            in_line_comment = true;
            current.push(c);
            i += 1;
            continue;
        }
        if !in_single && !in_double && c == '$' {
            match (&dollar, delimiter(i)) {
                (None, Some((tag, len))) => {
                    current.extend(chars[i..i + len].iter());
                    dollar = Some(tag);
                    i += len;
                    continue;
                }
                (Some(open), Some((tag, len))) if *open == tag => {
                    current.extend(chars[i..i + len].iter());
                    dollar = None;
                    i += len;
                    continue;
                }
                _ => {}
            }
        }
        if !in_double && !in_dollar && c == '\'' {
            in_single = !in_single;
        } else if !in_single && !in_dollar && c == '"' {
            in_double = !in_double;
        } else if !in_single && !in_double && !in_dollar && c == ';' {
            if !after_comments(&current).trim().is_empty() {
                out.push(current.trim().to_string());
            }
            current.clear();
            i += 1;
            continue;
        }
        current.push(c);
        i += 1;
    }
    if !after_comments(&current).trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_split_outside_quotes_dollar_bodies_and_comments() {
        let pieces = split_statements(
            "COMMENT ON TABLE t IS 'a; b'; SELECT $$x; y$$; -- only a comment; here\n",
        );
        assert_eq!(pieces.len(), 2);
        assert!(pieces[0].starts_with("COMMENT"));
        assert!(split_statements("-- nothing to run").is_empty());
    }

    #[test]
    fn a_read_is_told_from_a_write_by_its_first_word() {
        assert!(is_read("-- look\n(SELECT 1)"));
        assert!(is_read("with x as (select 1) from x"));
        assert!(!is_read("CREATE VIEW v AS SELECT 1"));
        assert!(is_use("use s"));
    }
}
