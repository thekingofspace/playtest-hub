//! Installing, updating, starting and removing a game.

use anyhow::{Context, Result, bail};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::index::{Entry, GameIndex};
use crate::net::Net;
use crate::shortcut::{self, Shortcut};
use crate::store::{Folders, Installed, remove_folder};

/// What an install is doing, for the progress bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Downloading { done: u64, total: Option<u64> },
    Unpacking,
}

/// Downloads the current release and puts it in place of the installed version, if any.
/// Until the new version is complete, the old one stays as it is.
pub fn install(
    net: &Net,
    folders: &Folders,
    entry: &Entry,
    game: &GameIndex,
    old: Option<&Installed>,
    on_desktop: bool,
    progress: &dyn Fn(Step),
) -> Result<Installed> {
    let build = game.build().with_context(|| {
        let system = if cfg!(windows) { "Windows" } else { "Linux" };
        format!("There is no {system} build yet")
    })?;
    let staging = folders.staging(&entry.id);
    remove_folder(&staging)?;
    let files = staging.join("files");
    fs::create_dir_all(&files).context("Couldn't create the download folder")?;

    let asset = game.asset_name(build);
    let download = staging.join("download");
    net.download(
        &net.asset_url(&entry.repo, game, build),
        &download,
        &|done, total| {
            progress(Step::Downloading { done, total });
        },
    )
    .with_context(|| {
        format!(
            "Couldn't download {asset} from release {}",
            game.release_tag()
        )
    })?;

    progress(Step::Unpacking);
    unpack(&download, &asset, &files, &build.exe)?;
    let root = find_root(&files, &build.exe)
        .with_context(|| format!("{asset} doesn't contain {}", build.exe))?;
    make_executable(&root.join(&build.exe))?;

    let target = folders.game(&entry.id);
    for kept in &game.keep {
        copy_over(&target.join(kept), &root.join(kept))
            .with_context(|| format!("Couldn't carry over {kept}"))?;
    }
    swap_in(&root, &target, &folders.previous(&entry.id))?;
    // The game is in place from here on: tidying up and the icon can't fail the install.
    let _ = remove_folder(&staging);

    let icon = game.icon.as_ref().and_then(|path| {
        let bytes = net.icon(entry, path).ok()?;
        save_icon(&bytes, &folders.icon(&entry.id)).ok()
    });
    let old_shortcuts = old.map_or(&[][..], |old| &old.shortcuts);
    let shortcuts = shortcut::replace(
        folders,
        old_shortcuts,
        &Shortcut {
            id: &entry.id,
            name: &game.name,
            description: &game.description,
            program: &target.join(&build.exe),
            args: &build.args,
            icon: icon.as_deref(),
        },
        on_desktop,
    );

    Ok(Installed {
        name: game.name.clone(),
        description: game.description.clone(),
        version: game.version.clone(),
        exe: build.exe.clone(),
        args: build.args.clone(),
        shortcuts,
    })
}

/// Removes the game's folder, icon and shortcuts.
pub fn uninstall(folders: &Folders, id: &str, installed: &Installed) -> Result<()> {
    let target = folders.game(id);
    // Moved first: if a file is in use this fails as a whole, not halfway through the folder.
    if target.exists() {
        let trash = folders.staging(id);
        remove_folder(&trash)?;
        fs::create_dir_all(trash.parent().expect("has a parent"))?;
        fs::rename(&target, &trash).context("Couldn't remove the game. Is it still open?")?;
        // Out of the way already: anything left here goes the next time the app starts.
        let _ = remove_folder(&trash);
    }
    shortcut::remove(&installed.shortcuts);
    let icon = folders.icon(id);
    let _ = fs::remove_file(icon.with_extension("ico"));
    let _ = fs::remove_file(icon);
    Ok(())
}

pub fn launch(folders: &Folders, id: &str, installed: &Installed) -> Result<Child> {
    let program = folders.game(id).join(&installed.exe);
    let mut command = Command::new(&program);
    command
        .args(&installed.args)
        .current_dir(program.parent().expect("has a parent"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        // Its own process group, so closing the app from a terminal leaves the game running.
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .spawn()
        .with_context(|| format!("Couldn't start {}", program.display()))
}

fn unpack(download: &Path, asset: &str, to: &Path, exe: &str) -> Result<()> {
    let name = asset.to_lowercase();
    let result = if name.ends_with(".zip") {
        File::open(download).map_err(Into::into).and_then(|file| {
            zip::ZipArchive::new(BufReader::new(file))?.extract(to)?;
            Ok(())
        })
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        File::open(download)
            .map_err(anyhow::Error::from)
            .and_then(|file| {
                tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(file))).unpack(to)?;
                Ok(())
            })
    } else if [".7z", ".rar", ".xz", ".bz2", ".zst"]
        .iter()
        .any(|end| name.ends_with(end))
    {
        bail!("{asset} is a kind of archive that isn't supported. Use .zip or .tar.gz");
    } else {
        // Not an archive: the release file is the game itself.
        let program = to.join(exe);
        fs::create_dir_all(program.parent().expect("has a parent"))?;
        fs::rename(download, program).map_err(Into::into)
    };
    result.with_context(|| format!("Couldn't unpack {asset}"))
}

/// The folder `exe` is relative to: the top of the archive, or the single folder inside it.
fn find_root(files: &Path, exe: &str) -> Option<PathBuf> {
    if files.join(exe).is_file() {
        return Some(files.to_owned());
    }
    let mut entries = fs::read_dir(files).ok()?.flatten();
    match (entries.next(), entries.next()) {
        (Some(only), None) if only.path().join(exe).is_file() => Some(only.path()),
        _ => None,
    }
}

#[cfg(unix)]
fn make_executable(program: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(program)?.permissions();
    permissions.set_mode(permissions.mode() | 0o755);
    fs::set_permissions(program, permissions).context("Couldn't make the game executable")
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}

/// Copies a file or folder over another. Fine if there is nothing to copy.
fn copy_over(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_over(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if from.is_file() {
        fs::create_dir_all(to.parent().expect("has a parent"))?;
        fs::copy(from, to)?;
    }
    Ok(())
}

/// Moves the new version into place, and the old one back if that fails.
fn swap_in(new: &Path, target: &Path, previous: &Path) -> Result<()> {
    remove_folder(previous)?;
    for path in [target, previous] {
        fs::create_dir_all(path.parent().expect("has a parent"))?;
    }
    let had_old = target.exists();
    if had_old {
        fs::rename(target, previous)
            .context("Couldn't replace the old version. Is the game still open?")?;
    }
    if let Err(error) = fs::rename(new, target) {
        if had_old {
            fs::rename(previous, target).context("Couldn't put the old version back")?;
        }
        return Err(error).context("Couldn't put the new version in place");
    }
    let _ = remove_folder(previous);
    Ok(())
}

/// Reads an icon at a size that is sharp in the list and on a desktop.
pub fn read_icon(bytes: &[u8]) -> Result<image::RgbaImage> {
    let image = image::load_from_memory(bytes).context("The icon isn't a PNG, JPEG or WebP")?;
    let image = if image.width().max(image.height()) > 256 {
        image.resize(256, 256, image::imageops::FilterType::Lanczos3)
    } else {
        image
    };
    Ok(image.into_rgba8())
}

/// Saves the icon as the PNG for the list and, on Windows, the ICO its shortcuts need.
/// Returns the one for shortcuts.
fn save_icon(bytes: &[u8], png: &Path) -> Result<PathBuf> {
    let image = read_icon(bytes)?;
    fs::create_dir_all(png.parent().expect("has a parent"))?;
    image.save(png)?;
    if cfg!(windows) {
        let ico = png.with_extension("ico");
        image.save(&ico)?;
        return Ok(ico);
    }
    Ok(png.to_owned())
}
