//! A stand-in for GitHub on this computer, and a throwaway home for the app.

use playtest_hub::net::Net;
use playtest_hub::store::Folders;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

pub struct FakeGitHub {
    files: Files,
    address: String,
}

impl FakeGitHub {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let files = Files::default();
        let served = files.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
                while request.read_line(&mut line).is_ok_and(|read| read > 2) {}
                let body = served.lock().unwrap().get(&path).cloned();
                let (status, body) = match body {
                    Some(body) => ("200 OK", body),
                    None => ("404 Not Found", Vec::new()),
                };
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream
                    .write_all(head.as_bytes())
                    .and_then(|()| stream.write_all(&body));
            }
        });
        Self { files, address }
    }

    pub fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(path.into(), body.into());
    }

    /// The API answers 404 to everything, so this also covers falling back to the raw server.
    pub fn net(&self) -> Net {
        Net::with_servers(
            &self.address,
            &format!("{}/api", self.address),
            &self.address,
        )
    }

    /// Pushes an index and a release of the demo game.
    pub fn release(&self, version: &str, files: &[(&str, &str)]) {
        self.index(version);
        self.put(
            &format!("/me/demo/releases/download/v{version}/demo-{version}.zip"),
            zip(files),
        );
    }

    pub fn index(&self, version: &str) {
        let index = format!(
            r#"{{"schema": 1, "name": "Demo Game", "description": "A small test", "version": "{version}",
                "icon": "art/icon.png", "keep": ["saves"],
                "windows": {{"asset": "demo-{{version}}.zip", "exe": "bin/demo"}},
                "linux": {{"asset": "demo-{{version}}.zip", "exe": "bin/demo"}}}}"#
        );
        self.put("/me/demo/HEAD/index.json", index);
        self.put(
            "/me/demo/HEAD/art/icon.png",
            include_bytes!("../../assets/icon.png"),
        );
    }
}

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub struct TempHome(PathBuf);

impl TempHome {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("playtest-hub-{}-{number}", std::process::id()));
        std::fs::create_dir_all(path.join("Desktop")).unwrap();
        Self(path)
    }

    pub fn folders(&self) -> Folders {
        let menu = (!cfg!(windows)).then(|| self.0.join("menu"));
        Folders {
            data: self.0.join("data"),
            desktop: Some(self.0.join("Desktop")),
            menu,
        }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[allow(dead_code)] // not every test file counts
pub fn count(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, Iterator::count)
}
