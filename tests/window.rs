//! Uses the window the way a player does.

mod common;

use common::{FakeGitHub, TempHome};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use playtest_hub::app::HubApp;
use playtest_hub::store::Store;
use std::time::{Duration, Instant};

type Window = Harness<'static, Option<HubApp>>;

fn open(github: &FakeGitHub, home: &TempHome) -> Window {
    let (net, store) = (github.net(), Store::open(home.folders()).unwrap());
    let mut parts = Some((net, store));
    let window = Harness::builder().with_size([920.0, 640.0]).build_ui_state(
        move |ui, app: &mut Option<HubApp>| {
            app.get_or_insert_with(|| {
                let (net, store) = parts.take().expect("opened once");
                HubApp::new(ui.ctx(), store, net)
            })
            .show(ui);
        },
        None,
    );
    settle(window)
}

/// Waits for the background work to finish and be shown.
fn settle(mut window: Window) -> Window {
    let start = Instant::now();
    loop {
        window.run_steps(2);
        if !window.state().as_ref().unwrap().is_busy() {
            window.run_steps(2);
            return window;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the app is still busy"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(window: Window, label: &str) -> Window {
    window.get_by_label(label).click();
    settle(window)
}

#[track_caller]
fn shows(window: &Window, text: &str) {
    assert!(
        window.query_by_label_contains(text).is_some(),
        "{text:?} isn't shown"
    );
}

#[test]
fn install_update_and_uninstall_with_the_buttons() {
    let (github, home) = (FakeGitHub::start(), TempHome::new());
    github.put(
        "/thekingofspace/playtest-hub/HEAD/index.json",
        r#"{"schema": 1, "games": [{"id": "demo", "repo": "me/demo"}, {"id": "gone", "repo": "me/gone"}]}"#,
    );
    github.release("1.0", &[("bin/demo", "one")]);

    let window = open(&github, &home);
    shows(&window, "Demo Game");
    shows(&window, "Couldn't read index.json from me/gone");
    let window = click(window, "Install");
    shows(&window, "Installed 1.0");

    // The other game's index turns up later. Trying again reads it, but installs nothing.
    github.put(
        "/me/gone/HEAD/index.json",
        r#"{"schema": 1, "name": "Late Game", "version": "2",
            "windows": {"asset": "a.zip", "exe": "a"}, "linux": {"asset": "a.zip", "exe": "a"}}"#,
    );
    let window = click(window, "Try again");
    shows(&window, "Late Game");
    assert!(window.query_by_label("Install").is_some());
    assert!(!home.folders().game("gone").exists());

    let window = click(window, "Refresh");
    shows(&window, "You have the latest version");

    github.release("1.1", &[("bin/demo", "two")]);
    let window = click(window, "Check all");
    shows(&window, "1.1 available");
    let window = click(window, "Update");
    shows(&window, "Updated to 1.1");
    drop(window);

    // Without a connection an installed game can still be played and removed.
    let window = open(&FakeGitHub::start(), &home);
    shows(&window, "Couldn't get the list of games");
    shows(&window, "Demo Game");
    assert!(window.query_by_label("Play").is_some());
    assert!(window.query_by_label("Refresh").is_none());
    let window = click(window, "Uninstall");
    shows(&window, "Uninstall Demo Game?");
    window.get_all_by_label("Uninstall").last().unwrap().click();
    let window = settle(window);
    assert!(window.query_by_label_contains("Demo Game").is_none());
    assert!(!home.folders().game("demo").exists());
}

#[test]
fn an_empty_list_says_so() {
    let (github, home) = (FakeGitHub::start(), TempHome::new());
    github.put(
        "/thekingofspace/playtest-hub/HEAD/index.json",
        r#"{"schema": 1, "games": []}"#,
    );
    shows(&open(&github, &home), "No games are listed yet.");
}
