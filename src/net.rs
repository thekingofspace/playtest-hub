//! Everything that is read from GitHub.

use anyhow::{Context, Result, anyhow};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;
use ureq::Agent;

use crate::config::{APP_SLUG, HUB_REPO, INDEX_FILE};
use crate::index::{Build, Entry, GameIndex, MainIndex};

const TEXT_LIMIT: u64 = 1024 * 1024;
const ICON_LIMIT: u64 = 8 * 1024 * 1024;

/// Whether an answer a few minutes old is good enough.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// The raw file server: no request limit, but up to five minutes behind a push.
    Cached,
    /// The GitHub API first (always current, 60 requests an hour), then the raw file server.
    Latest,
}

pub struct Net {
    agent: Agent,
    raw: String,
    api: String,
    web: String,
}

impl Net {
    pub fn github() -> Self {
        Self::with_servers(
            "https://raw.githubusercontent.com",
            "https://api.github.com",
            "https://github.com",
        )
    }

    /// Uses other servers in place of GitHub's; for tests.
    pub fn with_servers(raw: &str, api: &str, web: &str) -> Self {
        let agent = Agent::config_builder()
            .user_agent(concat!(
                env!("CARGO_PKG_NAME"),
                "/",
                env!("CARGO_PKG_VERSION")
            ))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self {
            agent,
            raw: raw.into(),
            api: api.into(),
            web: web.into(),
        }
    }

    pub fn main_index(&self, freshness: Freshness) -> Result<MainIndex> {
        let text = self
            .file(HUB_REPO, "HEAD", INDEX_FILE, TEXT_LIMIT, freshness)
            .context("Couldn't get the list of games")?;
        MainIndex::parse(&String::from_utf8_lossy(&text))
    }

    pub fn game_index(&self, entry: &Entry, freshness: Freshness) -> Result<GameIndex> {
        let text = self
            .file(
                &entry.repo,
                &entry.branch,
                &entry.index,
                TEXT_LIMIT,
                freshness,
            )
            .with_context(|| format!("Couldn't read {} from {}", entry.index, entry.repo))?;
        GameIndex::parse(&String::from_utf8_lossy(&text))
    }

    pub fn icon(&self, entry: &Entry, path: &str) -> Result<Vec<u8>> {
        self.file(
            &entry.repo,
            &entry.branch,
            path,
            ICON_LIMIT,
            Freshness::Cached,
        )
        .with_context(|| format!("Couldn't get the icon {path}"))
    }

    /// Where a build is downloaded from.
    pub fn asset_url(&self, repo: &str, game: &GameIndex, build: &Build) -> String {
        let tag = encode(&game.release_tag());
        let asset = encode(&game.asset_name(build));
        format!("{}/{repo}/releases/download/{tag}/{asset}", self.web)
    }

    /// Checks that a file is there without downloading it.
    pub fn exists(&self, url: &str) -> Result<()> {
        self.agent.head(url).call().map(|_| ()).map_err(explain)
    }

    /// Downloads to a file, calling `progress` with the bytes so far and the total, if known.
    pub fn download(
        &self,
        url: &str,
        to: &Path,
        progress: &dyn Fn(u64, Option<u64>),
    ) -> Result<()> {
        let mut response = self.agent.get(url).call().map_err(explain)?;
        let total = response.body().content_length();
        let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
        let mut file = std::fs::File::create(to).context("Couldn't create the download file")?;
        let mut buffer = vec![0; 256 * 1024];
        let mut done = 0;
        progress(0, total);
        loop {
            let read = reader
                .read(&mut buffer)
                .context("The download was interrupted")?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])
                .context("Couldn't save the download")?;
            done += read as u64;
            progress(done, total);
        }
        if let Some(total) = total.filter(|total| *total != done) {
            return Err(anyhow!(
                "The download stopped early ({done} of {total} bytes)"
            ));
        }
        Ok(())
    }

    fn file(
        &self,
        repo: &str,
        branch: &str,
        path: &str,
        limit: u64,
        freshness: Freshness,
    ) -> Result<Vec<u8>> {
        let (branch, path) = (encode(branch), encode(path));
        if freshness == Freshness::Latest {
            let url = format!("{}/repos/{repo}/contents/{path}?ref={branch}", self.api);
            let request = self
                .agent
                .get(&url)
                .header("Accept", "application/vnd.github.raw+json");
            // Over the request limit or unreachable: the raw server still answers.
            if let Ok(bytes) = read_all(request, limit) {
                return Ok(bytes);
            }
        }
        read_all(
            self.agent
                .get(format!("{}/{repo}/{branch}/{path}", self.raw)),
            limit,
        )
    }
}

fn read_all(
    request: ureq::RequestBuilder<ureq::typestate::WithoutBody>,
    limit: u64,
) -> Result<Vec<u8>> {
    let mut response = request
        .config()
        .timeout_global(Some(Duration::from_secs(45)))
        .build()
        .call()
        .map_err(explain)?;
    Ok(response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

fn explain(error: ureq::Error) -> anyhow::Error {
    match error {
        ureq::Error::StatusCode(404) => {
            anyhow!("it isn't there (404), or the repository is private")
        }
        ureq::Error::StatusCode(code) => anyhow!("GitHub answered with error {code}"),
        ureq::Error::HostNotFound => anyhow!("no internet connection"),
        other => other.into(),
    }
}

/// Percent-encodes everything but slashes and characters that are plain in a URL.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The servers to use: GitHub's, or the one in `PLAYTEST_HUB_SERVER` when developing.
pub fn from_environment() -> Net {
    let variable = format!("{}_SERVER", APP_SLUG.to_uppercase().replace('-', "_"));
    match std::env::var(variable) {
        Ok(server) => Net::with_servers(&server, &format!("{server}/api"), &server),
        Err(_) => Net::github(),
    }
}
