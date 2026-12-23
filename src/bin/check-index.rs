//! Checks an index before players see it.
//!
//! `check-index`                              the main index.json here, and every game it lists
//! `check-index <file> <owner/name>`          a game's index, and that its release files exist

use anyhow::{Context, Result, bail};
use playtest_hub::config::INDEX_FILE;
use playtest_hub::index::{GameIndex, MainIndex};
use playtest_hub::net::{Freshness, Net};
use std::fs;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let problems = match args.as_slice() {
        [] => check_main(),
        [file, repo] => check_local(file, repo),
        _ => Err(anyhow::anyhow!(
            "Usage: check-index [<index.json> <owner/name>]"
        )),
    };
    match problems {
        Ok(0) => {
            println!("All good.");
            ExitCode::SUCCESS
        }
        Ok(count) => {
            println!("{count} problem(s) found.");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

fn check_main() -> Result<usize> {
    let text = fs::read_to_string(INDEX_FILE).context("Couldn't read index.json")?;
    let index = MainIndex::parse(&text)?;
    let net = Net::github();
    let mut problems = index.problems.len();
    for problem in &index.problems {
        println!("FAIL  {problem}");
    }
    for entry in &index.games {
        println!("{} ({})", entry.id, entry.repo);
        match net.game_index(entry, Freshness::Latest) {
            Ok(game) => {
                problems += check_builds(&net, &entry.repo, &game);
                if let Some(icon) = &game.icon {
                    problems += report("icon", net.icon(entry, icon).map(|_| ()));
                }
            }
            Err(error) => problems += report("index", Err(error)),
        }
    }
    Ok(problems)
}

fn check_local(file: &str, repo: &str) -> Result<usize> {
    let text = fs::read_to_string(file).with_context(|| format!("Couldn't read {file}"))?;
    if !repo.contains('/') {
        bail!("The repository should look like owner/name");
    }
    let game = GameIndex::parse(&text)?;
    println!("{} {} ({repo})", game.name, game.version);
    Ok(check_builds(&Net::github(), repo, &game))
}

fn check_builds(net: &Net, repo: &str, game: &GameIndex) -> usize {
    [("windows", &game.windows), ("linux", &game.linux)]
        .into_iter()
        .filter_map(|(system, build)| Some((system, build.as_ref()?)))
        .map(|(system, build)| {
            let url = net.asset_url(repo, game, build);
            report(system, net.exists(&url).with_context(|| url.clone()))
        })
        .sum()
}

fn report(what: &str, result: Result<()>) -> usize {
    match result {
        Ok(()) => {
            println!("  ok    {what}");
            0
        }
        Err(error) => {
            println!("  FAIL  {what}: {error:#}");
            1
        }
    }
}
