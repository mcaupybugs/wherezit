//! Scores the model on saved snapshots: cargo run --release --example score [-- --see] [--only SNAPSHOT] [MODEL.gguf]
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use serde::Deserialize;
use wherezit::model::{Pick, Picker, VISION};
use wherezit::models::{self, LANGUAGE};
use wherezit::snapshot::Snapshot;

#[derive(Deserialize)]
struct Question {
    snapshot: String,
    ask: String,
    /// Names that count as right. A `*` at either end matches anything.
    accept: Vec<String>,
    held_out: bool,
    /// What was clicked before this screen, for later steps.
    #[serde(default)]
    clicked: Vec<String>,
}

fn main() -> Result<()> {
    let see = std::env::args().any(|a| a == "--see");
    let mut questions: Vec<Question> = serde_json::from_str(include_str!("../tests/questions.json"))?;
    if let Some(only) = std::env::args().skip_while(|a| a != "--only").nth(1) {
        questions.retain(|q| q.snapshot == only);
    }
    let folder = models::folder().join("../snaps");
    let mut snapshots = HashMap::new();
    for q in &questions {
        if !snapshots.contains_key(&q.snapshot) {
            snapshots.insert(q.snapshot.clone(), Snapshot::load(&folder.join(&q.snapshot))?);
        }
    }
    let language = std::env::args().skip(1).find(|a| a.ends_with(".gguf"));
    let language = language.map_or(LANGUAGE.path(), PathBuf::from);
    let vision = models::folder().join(VISION);
    let mut picker = Picker::load(&language, see.then_some(vision.as_path()))?;
    let mut right = [0; 2];
    let (mut reads, mut times) = (Vec::new(), Vec::new());
    for q in &questions {
        let snapshot = &snapshots[&q.snapshot];
        let start = Instant::now();
        let ready = picker.prepare(snapshot);
        reads.push(start.elapsed().as_millis());
        let start = Instant::now();
        let answer = ready.and_then(|_| picker.ask(&q.ask, &q.clicked));
        times.push(start.elapsed().as_millis());
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                println!("ERROR {}: {error}", q.ask);
                continue;
            }
        };
        let name = answer.label.clone();
        // The guide also stops when there is nothing new to click.
        let stops = !q.clicked.is_empty() && (name == "nothing" || q.clicked.contains(&name));
        // "(link)" accepts any link, for screens whose names are private.
        let link = snapshot.targets.iter().any(|t| Pick::Target(t.id) == answer.pick && t.role == "link");
        let ok = stops && q.accept == ["done"] || link && q.accept[0] == "(link)" || q.accept.iter().any(|a| fits(&name, a));
        right[q.held_out as usize] += ok as usize;
        println!(
            "{} {:>5} ms  {}{:<48} -> {}",
            if ok { "ok  " } else { "MISS" },
            times[times.len() - 1],
            if q.held_out { "(held out) " } else { "" },
            q.ask,
            name.chars().take(50).collect::<String>(),
        );
    }
    let held_out = questions.iter().filter(|q| q.held_out).count();
    times.sort();
    reads.sort();
    println!(
        "right: {}/{} to improve on, {}/{held_out} held out. Middle: screen {} ms, answer {} ms. Slowest answer {} ms",
        right[0],
        questions.len() - held_out,
        right[1],
        reads[reads.len() / 2],
        times[times.len() / 2],
        times[times.len() - 1],
    );
    Ok(())
}

fn fits(name: &str, pattern: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(rest), Some(_)) => name.contains(rest.trim_end_matches('*')),
        (Some(end), None) => name.ends_with(end),
        (None, Some(start)) => name.starts_with(start),
        (None, None) => name == pattern,
    }
}
