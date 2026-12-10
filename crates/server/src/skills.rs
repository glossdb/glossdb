//! The skills the server serves to agents: how to do one job in the lake.
//! The core's own are compiled in; a folder named at start adds more.

use std::path::{Path, PathBuf};

use rmcp::handler::server::skill_catalog::SkillCatalog;

/// The core's skills, each by its name with its files. The reference to look things up in is a file of `explore`.
const CORE: [(&str, &[(&str, &str)]); 5] = [
    (
        "explore",
        &[
            ("SKILL.md", include_str!("../../../skills/explore/SKILL.md")),
            (
                "reference.md",
                include_str!("../../../skills/explore/reference.md"),
            ),
        ],
    ),
    (
        "agree",
        &[("SKILL.md", include_str!("../../../skills/agree/SKILL.md"))],
    ),
    (
        "build",
        &[("SKILL.md", include_str!("../../../skills/build/SKILL.md"))],
    ),
    (
        "reload",
        &[("SKILL.md", include_str!("../../../skills/reload/SKILL.md"))],
    ),
    (
        "audit",
        &[("SKILL.md", include_str!("../../../skills/audit/SKILL.md"))],
    ),
];

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// The core's skills and those of each folder of `added`, laid out under
/// `root` and read from there. A folder of `added` holds one folder per
/// skill, each with its `SKILL.md`; one named like a skill already there
/// takes its place.
pub fn catalog(
    root: &Path,
    added: &[PathBuf],
) -> Result<SkillCatalog, Box<dyn std::error::Error + Send + Sync>> {
    if root.exists() {
        std::fs::remove_dir_all(root)?;
    }
    for (name, files) in CORE {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder)?;
        for (file, text) in files {
            std::fs::write(folder.join(file), text)?;
        }
    }
    for folder in added {
        copy(folder, root).map_err(|e| {
            format!(
                "the skills folder {} could not be read: {e}",
                folder.display()
            )
        })?;
    }
    Ok(SkillCatalog::from_dir(root)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(catalog: &SkillCatalog) -> Vec<String> {
        let mut names: Vec<String> = catalog
            .skills()
            .iter()
            .map(|s| s.frontmatter.name.clone())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_core_skills_are_served_and_a_folder_adds_its_own() {
        let dir = tempfile::tempdir().expect("a directory");
        let added = dir.path().join("added");
        std::fs::create_dir_all(added.join("extra")).expect("a folder");
        std::fs::write(
            added.join("extra").join("SKILL.md"),
            "---\nname: extra\ndescription: d1\n---\n\nt1\n",
        )
        .expect("a file");
        let core = catalog(&dir.path().join("a"), &[]).expect("the core's skills");
        assert_eq!(
            names(&core),
            ["agree", "audit", "build", "explore", "reload"]
        );
        let with = catalog(&dir.path().join("b"), &[added]).expect("with the folder");
        assert_eq!(
            names(&with),
            ["agree", "audit", "build", "explore", "extra", "reload"]
        );
        assert!(with.read_resource("skill://extra/SKILL.md").is_some());
        assert!(core.read_resource("skill://explore/reference.md").is_some());
    }
}
