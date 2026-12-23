# Playtest Hub

Installs and updates the games we're testing, on Windows and Linux.

## Get it

Download it from the [latest release](https://github.com/thekingofspace/playtest-hub/releases/latest):

- **Windows:** `playtest-hub-windows.exe`. Just run it. Windows may say it doesn't know the publisher; choose
  **More info → Run anyway**.
- **Linux:** `playtest-hub-linux.tar.gz`. Unpack it and run `playtest-hub`.

Every time it opens, it gets the current list of games.

| Button | What it does |
| --- | --- |
| **Install** | Downloads the game and puts its icon on your desktop. |
| **Play** | Starts it. |
| **Refresh** | Looks for an update and installs it. It says **Update** when there is one. |
| **Uninstall** | Removes the game, its icon and any saves in its folder. |
| **Check all** | Looks for new games and updates without installing anything. |

## Add your game

See [Add a game](docs/ADD-A-GAME.md).

## Work on the app

It's written in Rust with [egui](https://github.com/emilk/egui).

```sh
cargo run                        # the app
cargo test                       # everything, against a local stand-in for GitHub
cargo run --bin check-index      # check index.json and every game in it
```

The app's name and the repository it reads are in [`src/config.rs`](src/config.rs). While developing,
`PLAYTEST_HUB_DATA` moves the data folder, and `PLAYTEST_HUB_SERVER` reads files from another server laid out like
`raw.githubusercontent.com`.

Games and settings are in `~/.local/share/playtest-hub` on Linux and `%LOCALAPPDATA%\playtest-hub` on Windows.

**To release a new version of the app**, set `version` in `Cargo.toml`, commit, and push a matching tag:

```sh
git tag v0.1.0 && git push origin v0.1.0
```

GitHub then builds both systems and publishes the release.
