//! What is on this computer: folders, the list of installed games and the settings.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use crate::config::APP_SLUG;

/// The folders the app writes to.
#[derive(Debug, Clone)]
pub struct Folders {
    /// Holds everything the app owns.
    pub data: PathBuf,
    pub desktop: Option<PathBuf>,
    /// The application menu (Linux only).
    pub menu: Option<PathBuf>,
}

impl Folders {
    /// The usual folders for this user. `PLAYTEST_HUB_DATA` moves the data folder when developing.
    pub fn for_user() -> Result<Self> {
        let variable = format!("{}_DATA", APP_SLUG.to_uppercase().replace('-', "_"));
        let data = match std::env::var_os(variable) {
            Some(path) => PathBuf::from(path),
            None => dirs::data_local_dir()
                .context("This user has no data folder")?
                .join(APP_SLUG),
        };
        let menu = if cfg!(windows) {
            None
        } else {
            dirs::data_dir().map(|dir| dir.join("applications"))
        };
        Ok(Self {
            data,
            desktop: dirs::desktop_dir(),
            menu,
        })
    }

    pub fn game(&self, id: &str) -> PathBuf {
        self.data.join("games").join(id)
    }

    /// Where a new version is prepared. On the same disk as the games, so moving it is instant.
    pub fn staging(&self, id: &str) -> PathBuf {
        self.data.join("staging").join(id)
    }

    /// Where the old version waits while the new one takes its place.
    pub fn previous(&self, id: &str) -> PathBuf {
        self.data.join("previous").join(id)
    }

    pub fn icon(&self, id: &str) -> PathBuf {
        self.data.join("icons").join(format!("{id}.png"))
    }

    fn state(&self) -> PathBuf {
        self.data.join("state.json")
    }
}

/// An installed game. It holds enough to show, start and remove it without a connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Installed {
    pub name: String,
    pub description: String,
    pub version: String,
    /// The program to start, relative to the game's folder.
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub shortcuts: Vec<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub desktop_icons: bool,
    pub games: BTreeMap<String, Installed>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            desktop_icons: true,
            games: BTreeMap::new(),
        }
    }
}

/// The app's data, opened by one running copy of the app at a time.
pub struct Store {
    pub folders: Folders,
    pub state: State,
    _lock: File,
}

impl Store {
    pub fn open(folders: Folders) -> Result<Self> {
        fs::create_dir_all(&folders.data)
            .with_context(|| format!("Couldn't create {}", folders.data.display()))?;
        let lock = File::create(folders.data.join("lock")).context("Couldn't create the lock")?;
        if let Err(fs::TryLockError::WouldBlock) = lock.try_lock() {
            anyhow::bail!("{} is already open", crate::config::APP_NAME);
        }
        recover(&folders)?;

        let path = folders.state();
        let state = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
                // Keep the unreadable file for a look, and start over.
                let _ = fs::rename(&path, path.with_extension("broken.json"));
                State::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => State::default(),
            Err(error) => return Err(error).context("Couldn't read the list of installed games"),
        };
        Ok(Self {
            folders,
            state,
            _lock: lock,
        })
    }

    /// Writes the state next to the old one, then swaps them, so a crash can't leave half a file.
    pub fn save(&self) -> Result<()> {
        let path = self.folders.state();
        let new = path.with_extension("new");
        fs::write(&new, serde_json::to_vec_pretty(&self.state)?)
            .and_then(|()| fs::rename(&new, &path))
            .context("Couldn't save the list of installed games")
    }
}

/// Finishes or undoes an update the app was closed in the middle of.
fn recover(folders: &Folders) -> Result<()> {
    remove_folder(&folders.data.join("staging"))?;
    let previous = folders.data.join("previous");
    if let Ok(entries) = fs::read_dir(&previous) {
        for entry in entries.flatten() {
            let game = folders.data.join("games").join(entry.file_name());
            if !game.exists() {
                fs::rename(entry.path(), &game).context("Couldn't restore a game")?;
            }
        }
    }
    remove_folder(&previous)
}

/// Removes a folder and its contents; fine if it isn't there.
pub fn remove_folder(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("Couldn't remove {}", path.display()))
        }
        _ => Ok(()),
    }
}
