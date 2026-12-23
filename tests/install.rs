//! Installing, updating and removing, on real files.

mod common;

use common::{FakeGitHub, TempHome, count};
use playtest_hub::index::Entry;
use playtest_hub::install::{install, uninstall};
use playtest_hub::net::Freshness;
use playtest_hub::store::{Folders, Installed, Store};
use std::fs;

fn entry() -> Entry {
    serde_json::from_str(r#"{"id": "demo", "repo": "me/demo"}"#).unwrap()
}

fn get(
    github: &FakeGitHub,
    folders: &Folders,
    old: Option<&Installed>,
) -> anyhow::Result<Installed> {
    let net = github.net();
    let game = net.game_index(&entry(), Freshness::Latest)?;
    install(&net, folders, &entry(), &game, old, true, &|_| {})
}

#[test]
fn an_update_replaces_the_game_but_keeps_saves() {
    let (github, home) = (FakeGitHub::start(), TempHome::new());
    let folders = home.folders();
    let game = folders.game("demo");
    let desktop = folders.desktop.clone().unwrap();

    // The archive has a folder around everything, which shouldn't matter.
    github.release(
        "1.0",
        &[
            ("Demo/bin/demo", "one"),
            ("Demo/old-level", ""),
            ("Demo/saves/default", "new"),
        ],
    );
    let first = get(&github, &folders, None).unwrap();
    assert_eq!(fs::read_to_string(game.join("bin/demo")).unwrap(), "one");
    assert_eq!(count(&desktop), 1);
    assert!(folders.icon("demo").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(game.join("bin/demo"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "the game can be started");
    }

    fs::write(game.join("saves/default"), "my progress").unwrap();
    github.release("1.1", &[("bin/demo", "two"), ("saves/default", "new")]);
    let second = get(&github, &folders, Some(&first)).unwrap();
    assert_eq!(second.version, "1.1");
    assert_eq!(fs::read_to_string(game.join("bin/demo")).unwrap(), "two");
    assert_eq!(
        fs::read_to_string(game.join("saves/default")).unwrap(),
        "my progress"
    );
    assert!(!game.join("old-level").exists());
    assert_eq!(count(&desktop), 1, "the shortcut is replaced, not doubled");

    uninstall(&folders, "demo", &second).unwrap();
    assert!(!game.exists() && !folders.icon("demo").exists());
    assert_eq!(count(&desktop), 0);
    assert!(folders.menu.as_ref().is_none_or(|menu| count(menu) == 0));
}

#[test]
fn a_failed_update_leaves_the_old_version() {
    let (github, home) = (FakeGitHub::start(), TempHome::new());
    let folders = home.folders();
    github.release("1.0", &[("bin/demo", "one")]);
    let first = get(&github, &folders, None).unwrap();
    let still_there =
        || fs::read_to_string(folders.game("demo").join("bin/demo")).unwrap() == "one";

    github.index("1.1");
    let error = format!("{:#}", get(&github, &folders, Some(&first)).unwrap_err());
    assert!(
        error.contains("demo-1.1.zip") && error.contains("v1.1"),
        "{error}"
    );
    assert!(still_there());

    github.release("1.2", &[("bin/other", "two")]);
    let error = format!("{:#}", get(&github, &folders, Some(&first)).unwrap_err());
    assert!(error.contains("doesn't contain bin/demo"), "{error}");
    assert!(still_there());

    github.release("1.3", &[]);
    github.put("/me/demo/releases/download/v1.3/demo-1.3.zip", "not a zip");
    assert!(get(&github, &folders, Some(&first)).is_err());
    assert!(still_there());
}

#[test]
fn an_archive_cannot_write_outside_its_folder() {
    let (github, home) = (FakeGitHub::start(), TempHome::new());
    let folders = home.folders();
    github.release("1.0", &[("bin/demo", "one"), ("../../../escaped", "x")]);
    let _ = get(&github, &folders, None);
    for dir in [folders.data.parent().unwrap(), &folders.data] {
        assert!(!dir.join("escaped").exists());
    }
}

#[test]
fn an_interrupted_update_is_undone_at_the_next_start() {
    let home = TempHome::new();
    let folders = home.folders();
    // As left behind by a crash between moving the old version out and the new one in.
    fs::create_dir_all(folders.previous("demo")).unwrap();
    fs::write(folders.previous("demo").join("demo"), "one").unwrap();
    fs::create_dir_all(folders.data.join("games")).unwrap();
    fs::create_dir_all(folders.staging("demo")).unwrap();

    let store = Store::open(folders.clone()).unwrap();
    assert_eq!(
        fs::read_to_string(folders.game("demo").join("demo")).unwrap(),
        "one"
    );
    assert!(!folders.staging("demo").exists() && !folders.previous("demo").exists());

    assert!(
        Store::open(folders.clone()).is_err(),
        "a second copy of the app is refused"
    );
    drop(store);
    assert!(Store::open(folders).is_ok());
}
