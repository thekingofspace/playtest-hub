//! Desktop icons: `.lnk` files on Windows, `.desktop` files on Linux.

use std::fs;
use std::path::{Path, PathBuf};

use crate::store::Folders;

/// What a shortcut shows and starts.
pub struct Shortcut<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub program: &'a Path,
    pub args: &'a [String],
    pub icon: Option<&'a Path>,
}

/// Replaces a game's shortcuts and returns the new ones. A shortcut that can't be made is left
/// out: the game still starts from the app.
pub fn replace(
    folders: &Folders,
    old: &[PathBuf],
    shortcut: &Shortcut,
    on_desktop: bool,
) -> Vec<PathBuf> {
    remove(old);
    let mut made = Vec::new();
    let desktop = folders
        .desktop
        .as_ref()
        .filter(|dir| on_desktop && dir.is_dir());
    // The menu entry matters where the desktop shows no icons, such as GNOME.
    for dir in desktop.into_iter().chain(&folders.menu) {
        match fs::create_dir_all(dir)
            .map_err(Into::into)
            .and_then(|()| system::create(dir, shortcut))
        {
            Ok(path) => made.push(path),
            Err(error) => eprintln!("Couldn't create a shortcut in {}: {error:#}", dir.display()),
        }
    }
    made
}

pub fn remove(shortcuts: &[PathBuf]) {
    for path in shortcuts {
        let _ = fs::remove_file(path);
    }
}

#[cfg(not(windows))]
mod system {
    use super::Shortcut;
    use crate::config::APP_SLUG;
    use anyhow::Result;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub fn create(dir: &Path, shortcut: &Shortcut) -> Result<PathBuf> {
        let path = dir.join(format!("{APP_SLUG}-{}.desktop", shortcut.id));
        fs::write(&path, entry(shortcut))?;
        // Desktops only start entries that are executable; GNOME also wants them marked trusted.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        let _ = Command::new("gio")
            .args(["set", "-t", "string"])
            .arg(&path)
            .args(["metadata::trusted", "true"])
            .output();
        Ok(path)
    }

    fn entry(shortcut: &Shortcut) -> String {
        let program = shortcut.program.to_string_lossy();
        let folder = shortcut
            .program
            .parent()
            .unwrap_or(Path::new("/"))
            .to_string_lossy();
        let mut command = quote(&program);
        for arg in shortcut.args {
            command.push(' ');
            command.push_str(&quote(arg));
        }
        let mut text = format!(
            "[Desktop Entry]\nType=Application\nName={}\nComment={}\nExec={}\nPath={}\nTerminal=false\nCategories=Game;\n",
            escape(shortcut.name),
            escape(shortcut.description),
            escape(&command),
            escape(&folder),
        );
        if let Some(icon) = shortcut.icon {
            text.push_str(&format!("Icon={}\n", escape(&icon.to_string_lossy())));
        }
        text
    }

    /// Quotes one argument of `Exec`.
    fn quote(arg: &str) -> String {
        let mut out = String::from("\"");
        for c in arg.chars() {
            match c {
                '"' | '`' | '$' | '\\' => out.extend(['\\', c]),
                '%' => out.push_str("%%"),
                _ => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// Escapes a value of the file format, on top of any quoting.
    fn escape(value: &str) -> String {
        value
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn quotes_what_the_shell_would_read() {
            let text = entry(&Shortcut {
                id: "demo",
                name: "Demo\nExec=evil",
                description: "",
                program: Path::new("/home/me/My $Games/100%/demo"),
                args: &["--name=a b".into()],
                icon: None,
            });
            assert!(text.contains("\nExec=\"/home/me/My \\\\$Games/100%%/demo\" \"--name=a b\"\n"));
            assert_eq!(
                text.lines()
                    .filter(|line| line.starts_with("Exec="))
                    .count(),
                1
            );
        }
    }
}

#[cfg(windows)]
mod system {
    use super::Shortcut;
    use crate::config::APP_NAME;
    use anyhow::Result;
    use std::path::{Path, PathBuf};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        IPersistFile,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};

    pub fn create(dir: &Path, shortcut: &Shortcut) -> Result<PathBuf> {
        let path = free_name(dir, shortcut.name);
        let folder = shortcut.program.parent().unwrap_or(dir);
        // SAFETY: plain COM calls on this thread, with strings that outlive them. The thread
        // ends after the install, which also ends its use of COM.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(shortcut.program))?;
            link.SetWorkingDirectory(&HSTRING::from(folder))?;
            link.SetDescription(&HSTRING::from(shortcut.description))?;
            if !shortcut.args.is_empty() {
                let args: Vec<_> = shortcut.args.iter().map(|arg| quote(arg)).collect();
                link.SetArguments(&HSTRING::from(args.join(" ")))?;
            }
            if let Some(icon) = shortcut.icon {
                link.SetIconLocation(&HSTRING::from(icon), 0)?;
            }
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(path.as_path()), true)?;
        }
        Ok(path)
    }

    /// The file's name is what the desktop shows. Never takes the place of someone else's file.
    fn free_name(dir: &Path, name: &str) -> PathBuf {
        let name: String = name
            .chars()
            .filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c))
            .collect();
        let name = name.trim().trim_end_matches('.');
        let plain = dir.join(format!("{name}.lnk"));
        if !name.is_empty() && !plain.exists() {
            return plain;
        }
        (1..)
            .map(|n| match n {
                1 => dir.join(format!("{name} ({APP_NAME}).lnk")),
                _ => dir.join(format!("{name} ({APP_NAME} {n}).lnk")),
            })
            .find(|path| !path.exists())
            .expect("some number is free")
    }

    /// Quotes one argument the way Windows programs split their command line.
    fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.into();
        }
        let mut out = String::from("\"");
        let mut slashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => {
                    out.push_str(&"\\".repeat(slashes + 1));
                    slashes = 0;
                }
                _ => slashes = 0,
            }
            out.push(c);
        }
        out.push_str(&"\\".repeat(slashes));
        out.push('"');
        out
    }
}
