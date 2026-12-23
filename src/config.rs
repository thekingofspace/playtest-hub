//! The few values to change when the app is renamed or forked.

/// Shown in the window title and on shortcuts.
pub const APP_NAME: &str = "Playtest Hub";
/// Used for the data folder, the lock and the names of `.desktop` files.
pub const APP_SLUG: &str = "playtest-hub";
/// The GitHub repository whose `index.json` lists the games.
pub const HUB_REPO: &str = "thekingofspace/playtest-hub";
/// The name of the index file, in the hub's repository and (by default) in each game's.
pub const INDEX_FILE: &str = "index.json";
