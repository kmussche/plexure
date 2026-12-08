//! Skills for AI coding agents: the user documentation, installed in a project where
//! an agent looks for it (the [Agent Skills](https://agentskills.io) layout, a
//! directory with a `SKILL.md`).

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// A supported agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    /// Claude Code.
    Claude,
    Pi,
}

impl Agent {
    /// Every supported agent.
    pub const ALL: [Self; 2] = [Self::Claude, Self::Pi];

    /// Where the skill goes, relative to the project directory.
    pub fn skill_path(self) -> &'static str {
        match self {
            Self::Claude => ".claude/skills/plexure/SKILL.md",
            Self::Pi => ".pi/skills/plexure/SKILL.md",
        }
    }
}

/// Marks a file as written by Plexure, which may then replace it.
const MARKER: &str = "<!-- Written by `plexure agent setup`";

/// The contents of the `SKILL.md`, from the user documentation.
pub fn skill(guide: &str) -> String {
    format!(
        "---\n\
         name: plexure\n\
         description: Write and run Python files for Plexure, which turns decorated functions \
         into a parameterized compute graph with a UI showing parameters, data frames, images \
         and plots; its command line sets parameters, computes and shows results. Use when code \
         imports `plexure`, or the user mentions Plexure, its nodes or `plexure ui` / \
         `plexure web`, and to run such computations yourself or join the session the user \
         has open (`plexure sessions`).\n\
         ---\n\n\
         {MARKER} (version {version}); run `plexure agent update` to update. -->\n\n\
         {guide}",
        version = crate::version(),
    )
}

/// What [`install`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    Created(PathBuf),
    Updated(PathBuf),
    Unchanged(PathBuf),
}

impl fmt::Display for Installed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, path) = match self {
            Self::Created(path) => ("installed", path),
            Self::Updated(path) => ("updated", path),
            Self::Unchanged(path) => ("already up to date:", path),
        };
        write!(f, "{what} {}", path.display())
    }
}

/// Writes the skill for `agent` into the project directory `project`, which must
/// exist. A file that Plexure did not write is only replaced with `force`.
pub fn install(
    agent: Agent,
    project: &Path,
    guide: &str,
    force: bool,
) -> Result<Installed, String> {
    if !project.is_dir() {
        return Err(format!("{} is not a directory", project.display()));
    }
    let path = project.join(agent.skill_path());
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let contents = skill(guide);
    let old = match fs::read(&path) {
        Ok(old) => Some(old),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(failed(e)),
    };
    if let Some(old) = &old {
        if old == contents.as_bytes() {
            return Ok(Installed::Unchanged(path));
        }
        if !force && !String::from_utf8_lossy(old).contains(MARKER) {
            return Err(format!(
                "{} exists and was not written by Plexure; use --force to replace it",
                path.display()
            ));
        }
    }
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).map_err(failed)?;
    }
    fs::write(&path, contents).map_err(failed)?;
    Ok(if old.is_some() {
        Installed::Updated(path)
    } else {
        Installed::Created(path)
    })
}

/// Writes the skills of the project directory `project` again: those of the agents
/// which have one there, saying for each what [`install`] did. None is added.
pub fn update(
    project: &Path,
    guide: &str,
    force: bool,
) -> Result<Vec<Result<Installed, String>>, String> {
    if !project.is_dir() {
        return Err(format!("{} is not a directory", project.display()));
    }
    Ok(Agent::ALL
        .into_iter()
        // What cannot be looked at is left to `install` to report.
        .filter(|agent| {
            project
                .join(agent.skill_path())
                .try_exists()
                .unwrap_or(true)
        })
        .map(|agent| install(agent, project, guide, force))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh, empty directory.
    fn project(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("plexure-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn installs_and_updates_the_skill() {
        let dir = project("skill");
        for agent in [Agent::Claude, Agent::Pi] {
            let path = dir.join(agent.skill_path());
            let created = install(agent, &dir, "# one\n", false).unwrap();
            assert_eq!(created, Installed::Created(path.clone()));
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.starts_with("---\nname: plexure\ndescription: "));
            assert!(text.ends_with("# one\n"));
            let same = install(agent, &dir, "# one\n", false).unwrap();
            assert_eq!(same, Installed::Unchanged(path.clone()));
            let updated = install(agent, &dir, "# two\n", false).unwrap();
            assert_eq!(updated, Installed::Updated(path));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn updates_the_skills_which_are_there() {
        let dir = project("update");
        let [claude, pi] = Agent::ALL.map(|agent| dir.join(agent.skill_path()));
        assert_eq!(update(&dir, "# one\n", false), Ok(vec![]));
        assert!(!claude.exists() && !pi.exists());

        install(Agent::Pi, &dir, "# one\n", false).unwrap();
        let updated = update(&dir, "# two\n", false).unwrap();
        assert_eq!(updated, [Ok(Installed::Updated(pi.clone()))]);
        assert!(!claude.exists());

        // A file others wrote does not keep the other skills from being updated.
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        fs::write(&claude, "mine").unwrap();
        let updated = update(&dir, "# three\n", false).unwrap();
        assert!(updated[0].is_err());
        assert_eq!(updated[1], Ok(Installed::Updated(pi.clone())));
        assert_eq!(fs::read_to_string(&claude).unwrap(), "mine");
        let forced = update(&dir, "# three\n", true).unwrap();
        assert_eq!(
            forced,
            [Ok(Installed::Updated(claude)), Ok(Installed::Unchanged(pi))]
        );
        assert!(update(&dir.join("none"), "g", false).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_files_others_wrote() {
        let dir = project("foreign");
        let path = dir.join(Agent::Claude.skill_path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "mine").unwrap();
        assert!(install(Agent::Claude, &dir, "g", false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        install(Agent::Claude, &dir, "g", true).unwrap();
        assert!(fs::read_to_string(&path).unwrap().ends_with("g"));
        assert!(install(Agent::Pi, &dir.join("none"), "g", false).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
