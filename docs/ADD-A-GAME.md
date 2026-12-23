# Add a game to Playtest Hub

Two small files put a game in the app:

- **Your game's index**, an `index.json` in your game's own repository. It says what the game is and which release is
  current. You change it for every update.
- **The main index**, the `index.json` in [this repository](../index.json). It lists where the games are. You add your
  game to it once.

The builds themselves are ordinary GitHub releases of your repository.

## Before you start

The repository with the index and the releases has to be **public**, because the app downloads without signing in. To
keep your source private, make a second, public repository just for the index, the icon and the releases, and use that
one everywhere below.

## 1. Pack the game

Make one archive per system: `.zip` or `.tar.gz`. Put in everything the game needs to run. A single folder around it
all is fine. If the game is only one file, you can attach that file as it is.

## 2. Write your game's index

Create `index.json` at the top of your repository:

```json
{
  "$schema": "https://raw.githubusercontent.com/thekingofspace/playtest-hub/main/schema/game.schema.json",
  "schema": 1,
  "name": "My Game",
  "description": "One or two sentences about the game.",
  "version": "0.1.0",
  "icon": "icon.png",
  "notes": "Please try the second boss.",
  "keep": ["saves"],
  "windows": { "asset": "my-game-windows.zip", "exe": "MyGame.exe" },
  "linux": { "asset": "my-game-linux.zip", "exe": "MyGame.x86_64" }
}
```

| Field | Needed | What it is |
| --- | --- | --- |
| `schema` | yes | The format of this file. Always `1` for now. |
| `name` | yes | The name players see. |
| `version` | yes | The version players should have. Letters, digits and `- _ . + /`. |
| `windows`, `linux` | at least one | The build for that system. Leave one out if you don't have it. |
| `asset` | yes, in a build | The exact name of the file attached to the release. |
| `exe` | yes, in a build | The program to start: its path inside the archive, with `/` between folders. |
| `args` | no | A list of arguments to start the program with. |
| `description` | no | A sentence or two under the name. |
| `icon` | no | A square PNG in your repository, best at 256 by 256. Used in the list and on the desktop. |
| `notes` | no | What you want tested in this version. |
| `keep` | no | Files and folders inside the game's folder to carry over in an update. |
| `tag` | no | The release's tag. Without it: `v` and the version, such as `v0.1.0`. |

You can write `{version}` in `asset` and `tag`, for example `"asset": "my-game-{version}-linux.zip"`. Then only
`version` changes from one update to the next.

**Saves.** An update replaces the game's whole folder. If your game saves next to its program, list those files in
`keep`, or players lose them. Games that save in the user's own folders (Godot's `user://`, Unity's
`persistentDataPath`) don't need it.

## 3. Make the release

The tag has to match your index. On the website: **Releases → Draft a new release**, choose the tag, attach the files,
publish. Or with the `gh` command:

```sh
gh release create v0.1.0 my-game-windows.zip my-game-linux.zip --title "My Game 0.1.0" --notes "First test build"
```

Drafts can't be downloaded by players, so make sure it's published. Then push `index.json`.

## 4. Check it

With [Rust](https://rustup.rs) installed, in a copy of this repository:

```sh
cargo run --bin check-index -- path/to/your/index.json your-name/my-game
```

It reads your index and makes sure each release file is really there. Without Rust, skip this: the same check runs on
the pull request in the next step.

## 5. Add it to the main index

Add an entry to `games` in this repository's `index.json`, in a pull request:

```json
{ "id": "my-game", "repo": "your-name/my-game" }
```

| Field | Needed | What it is |
| --- | --- | --- |
| `id` | yes | Lowercase letters, digits and dashes. It names the folder on players' computers, so don't change it later. |
| `repo` | yes | `owner/name` on GitHub, not a full link. |
| `index` | no | Where your index is, if not `index.json` at the top. |
| `branch` | no | The branch to read it from, if not your default branch. |
| `name`, `description` | no | Shown if your own index can't be read. |

Once it's merged, the game shows up for everyone the next time they open the app.

## Publish an update

1. Publish the new release with its files.
2. Change `version` (and `notes`) in your index, and push.

Do it in that order: as soon as the index changes, players are offered the update, and the files need to be there.

Players see **Update** when they open the app or press **Check all**. **Refresh** on a game looks for an update and
installs it right away. GitHub can take up to five minutes to show a push to an app that is just being opened; both
buttons ask for the newest version directly.

**To go back to an older version**, set `version` back to it. Any version other than the installed one counts as an
update.

**To take a game down**, remove its entry from the main index. Players who have it can still play and uninstall it.

## When something is wrong

| The app says | Usual cause |
| --- | --- |
| Couldn't read index.json … 404 | The repository is private, or the file isn't on the default branch. |
| Couldn't download … 404 | The tag or `asset` doesn't match the release exactly, or the release is a draft. |
| … doesn't contain … | `exe` isn't the path inside the archive. Capital letters count. |
| Not on Linux yet / Not on Windows yet | Your index has no section for that system. |
| Is the game still open? | Windows can't replace a running game. Close it and try again. |
