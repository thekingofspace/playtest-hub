//! The two index files: the main one (which games exist) and each game's own (its current version).

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::path::{Component, Path};

use crate::config::INDEX_FILE;

/// The index format this version of the app understands.
pub const SCHEMA: u32 = 1;

/// One line of the main index: where a game lives.
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub id: String,
    pub repo: String,
    #[serde(default = "default_index")]
    pub index: String,
    /// Branch, tag or commit to read the game's index from. `HEAD` is the default branch.
    #[serde(default = "default_branch")]
    pub branch: String,
    pub name: Option<String>,
    pub description: Option<String>,
}

fn default_index() -> String {
    INDEX_FILE.into()
}

fn default_branch() -> String {
    "HEAD".into()
}

/// The main index. A broken entry is reported on its own and never hides the other games.
#[derive(Debug, Default)]
pub struct MainIndex {
    pub games: Vec<Entry>,
    pub problems: Vec<String>,
}

/// A game's own index: what it is and which release is current.
#[derive(Debug, Clone, Deserialize)]
pub struct GameIndex {
    pub schema: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub version: String,
    /// The release's tag. `{version}` is replaced by the version.
    #[serde(default = "default_tag")]
    pub tag: String,
    /// Path of a PNG in the game's repository.
    pub icon: Option<String>,
    /// What testers should look at in this version.
    pub notes: Option<String>,
    /// Files and folders inside the game's folder that survive an update.
    #[serde(default)]
    pub keep: Vec<String>,
    pub windows: Option<Build>,
    pub linux: Option<Build>,
}

fn default_tag() -> String {
    "v{version}".into()
}

/// How to get and start the game on one platform.
#[derive(Debug, Clone, Deserialize)]
pub struct Build {
    /// Name of the file attached to the release. `{version}` is replaced by the version.
    pub asset: String,
    /// The program to start, relative to the top of the archive.
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl MainIndex {
    pub fn parse(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Raw {
            schema: u32,
            games: Vec<serde_json::Value>,
        }
        let raw: Raw = serde_json::from_str(text).context("the main index isn't valid")?;
        check_schema(raw.schema)?;

        let mut index = Self::default();
        for (position, value) in raw.games.into_iter().enumerate() {
            let label = value["id"]
                .as_str()
                .map_or_else(|| format!("Game {}", position + 1), str::to_owned);
            let entry = serde_json::from_value::<Entry>(value)
                .map_err(anyhow::Error::from)
                .and_then(|entry| entry.check().map(|()| entry));
            match entry {
                Ok(entry) if index.games.iter().any(|other| other.id == entry.id) => {
                    index
                        .problems
                        .push(format!("{label}: this id is listed twice"));
                }
                Ok(entry) => index.games.push(entry),
                Err(error) => index.problems.push(format!("{label}: {error:#}")),
            }
        }
        Ok(index)
    }
}

impl Entry {
    fn check(&self) -> Result<()> {
        check_id(&self.id)?;
        check_repo(&self.repo)?;
        check_path("index", &self.index)?;
        check_ref("branch", &self.branch)
    }
}

impl GameIndex {
    pub fn parse(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Version {
            schema: u32,
        }
        // Checked first: a newer format may not parse as this one at all.
        let version: Version =
            serde_json::from_str(text).context("the game's index isn't valid")?;
        check_schema(version.schema)?;

        let index: Self = serde_json::from_str(text).context("the game's index isn't valid")?;
        ensure!(!index.name.trim().is_empty(), "\"name\" is empty");
        check_ref("version", &index.version)?;
        check_ref("tag", &index.release_tag())?;
        if let Some(icon) = &index.icon {
            check_path("icon", icon)?;
        }
        for keep in &index.keep {
            check_path("keep", keep)?;
        }
        ensure!(
            index.windows.is_some() || index.linux.is_some(),
            "it needs a \"windows\" or a \"linux\" section"
        );
        for build in [&index.windows, &index.linux].into_iter().flatten() {
            check_path("exe", &build.exe)?;
            check_path("asset", &build.asset)?;
            ensure!(
                !build.asset.contains('/'),
                "\"asset\" is the name of a release file, without folders"
            );
        }
        Ok(index)
    }

    /// The build for the system the app is running on.
    pub fn build(&self) -> Option<&Build> {
        if cfg!(windows) {
            self.windows.as_ref()
        } else {
            self.linux.as_ref()
        }
    }

    pub fn release_tag(&self) -> String {
        self.fill(&self.tag)
    }

    pub fn asset_name(&self, build: &Build) -> String {
        self.fill(&build.asset)
    }

    fn fill(&self, text: &str) -> String {
        text.replace("{version}", &self.version)
    }
}

fn check_schema(schema: u32) -> Result<()> {
    ensure!(schema != 0, "\"schema\" should be {SCHEMA}");
    ensure!(
        schema <= SCHEMA,
        "it needs a newer version of {}. Download the latest one from GitHub",
        crate::config::APP_NAME
    );
    Ok(())
}

/// Ids name folders on the player's computer, so only plain characters are allowed.
fn check_id(id: &str) -> Result<()> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    ensure!(
        !id.is_empty() && id.len() <= 64 && id.chars().all(plain) && !id.starts_with('-'),
        "\"id\" may only use lowercase letters, digits and dashes"
    );
    Ok(())
}

fn check_repo(repo: &str) -> Result<()> {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    match repo.split_once('/') {
        Some((owner, name)) if plain(owner) && plain(name) => Ok(()),
        _ => bail!("\"repo\" should look like \"owner/name\", not a full link"),
    }
}

fn check_ref(field: &str, value: &str) -> Result<()> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.+/".contains(c);
    ensure!(
        !value.is_empty() && value.chars().all(plain) && !value.contains(".."),
        "\"{field}\" may only use letters, digits and - _ . + /"
    );
    Ok(())
}

/// Accepts only paths that stay inside the folder they are joined to, on both systems.
fn check_path(field: &str, value: &str) -> Result<()> {
    let inside = !value.is_empty()
        && !value.contains(['\\', ':', '\0'])
        && Path::new(value)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    ensure!(
        inside,
        "\"{field}\" should be a relative path with forward slashes: {value:?}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = r#"{
        "$schema": "ignored", "schema": 1, "name": "Demo", "version": "1.2.0",
        "windows": {"asset": "demo-{version}-win.zip", "exe": "Demo.exe"},
        "linux": {"asset": "demo.tar.gz", "exe": "bin/demo", "args": ["--test"]}
    }"#;

    #[test]
    fn fills_in_the_version() {
        let game = GameIndex::parse(GAME).unwrap();
        assert_eq!(game.release_tag(), "v1.2.0");
        assert_eq!(
            game.asset_name(game.windows.as_ref().unwrap()),
            "demo-1.2.0-win.zip"
        );
    }

    #[test]
    fn one_bad_entry_does_not_hide_the_others() {
        let index = MainIndex::parse(
            r#"{"schema": 1, "games": [
                {"id": "good", "repo": "me/good"},
                {"id": "../bad", "repo": "me/bad"},
                {"id": "good", "repo": "me/again"},
                {"id": "link", "repo": "https://github.com/me/link"},
                {"repo": "me/no-id"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(index.games.len(), 1);
        assert_eq!(index.games[0].index, "index.json");
        assert_eq!(index.problems.len(), 4, "{:?}", index.problems);
    }

    #[test]
    fn refuses_paths_that_leave_the_folder() {
        for bad in ["../x", "/etc/x", "a/../../x", "C:/x", "a\\\\b", ""] {
            let text = GAME.replace("bin/demo", bad);
            assert!(GameIndex::parse(&text).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn a_newer_format_asks_for_a_newer_app() {
        let error = GameIndex::parse(r#"{"schema": 2, "something": "else"}"#).unwrap_err();
        assert!(format!("{error:#}").contains("newer version"));
    }

    #[test]
    fn the_guide_and_the_main_index_are_valid() {
        let guide = include_str!("../docs/ADD-A-GAME.md");
        let mut examples = guide
            .split("```json\n")
            .skip(1)
            .map(|rest| rest.split("```").next().unwrap());
        GameIndex::parse(examples.next().unwrap()).unwrap();
        let entry = examples.next().unwrap();
        let main = MainIndex::parse(&format!(r#"{{"schema": 1, "games": [{entry}]}}"#)).unwrap();
        assert_eq!((main.games.len(), main.problems.len()), (1, 0));

        let ours = MainIndex::parse(include_str!("../index.json")).unwrap();
        assert!(ours.problems.is_empty(), "{:?}", ours.problems);
    }
}
