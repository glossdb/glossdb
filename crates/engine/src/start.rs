//! The statements the engine starts with: they attach the lake `AS lake`.

/// A lake in a folder of this machine: its catalog and its files.
pub fn workspace(dir: &std::path::Path) -> String {
    format!(
        "ATTACH {} AS lake (DATA_PATH {});",
        text(&format!(
            "ducklake:{}",
            dir.join("catalog.ducklake").display()
        )),
        text(&format!("{}/", dir.join("warehouse").display()))
    )
}

/// An init file with its values in place: each `${NAME}` becomes the value `environment` has for the name, as a
/// SQL string. Err: the names that have none.
pub fn filled(
    file: &str,
    mut environment: impl FnMut(&str) -> Option<String>,
) -> Result<String, Vec<String>> {
    let mut out = String::new();
    let mut missing: Vec<String> = Vec::new();
    let mut rest = file;
    while let Some((before, after)) = rest.split_once("${") {
        out.push_str(before);
        let Some((name, after)) = after.split_once('}') else {
            out.push_str("${");
            rest = after;
            continue;
        };
        match environment(name) {
            Some(value) => out.push_str(&text(&value)),
            None if missing.iter().any(|m| m == name) => {}
            None => missing.push(name.to_string()),
        }
        rest = after;
    }
    out.push_str(rest);
    if missing.is_empty() {
        Ok(out)
    } else {
        Err(missing)
    }
}

/// What the engine says of a start that failed, with the names in place of the values: it repeats the statement,
/// and a message ends in a log. Its excerpt of the statement goes, since it may cut a value in two.
pub fn without_values(message: &str, values: &[(String, String)]) -> String {
    let message = message.split("\n\nLINE ").next().unwrap_or_default();
    values
        .iter()
        .fold(message.to_string(), |said, (name, value)| {
            said.replace(&value.replace('\'', "''"), &format!("${{{name}}}"))
                .replace(value, &format!("${{{name}}}"))
        })
}

pub(crate) fn text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
