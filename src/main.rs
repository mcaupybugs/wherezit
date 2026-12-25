use std::io::IsTerminal;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use wherezit::Target;
use wherezit::{capture, draw, guide, single};
use wherezit::overlay::{Outcome, Overlay};
use wherezit::scan::{detector, pick, scan};
use wherezit::snapshot::Snapshot;

const USAGE: &str = "usage:
  wherezit [listen] [--app NAME]
  wherezit ask <QUESTION> [--app NAME]
  wherezit point <NUMBER or NAME> [--app NAME] [--say TEXT] [--seconds N]
  wherezit targets [--app NAME] [--out FOLDER]";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    // Opened from Finder, there are no arguments.
    let command = args.next().unwrap_or_else(|| {
        if !std::io::stdout().is_terminal() {
            log_to_file();
        }
        "listen".into()
    });
    let wanted = match command.as_str() {
        "listen" | "targets" => String::new(),
        "ask" | "point" => args.next().context(USAGE)?,
        _ => bail!(USAGE),
    };
    let (mut app, mut out, mut say, mut seconds) = (None, PathBuf::from("out"), None, 8.0);
    while let Some(flag) = args.next() {
        let value = args.next().context(USAGE)?;
        match flag.as_str() {
            "--app" => app = Some(value),
            "--out" => out = value.into(),
            "--say" => say = Some(value),
            "--seconds" => seconds = value.parse().context("--seconds needs a number")?,
            _ => bail!(USAGE),
        }
    }
    let limit = Duration::try_from_secs_f64(seconds)?;

    let _only = single::take_over()?;
    match command.as_str() {
        "listen" => return guide::listen(app),
        "ask" => return guide::ask(app, wanted),
        _ => {}
    }

    capture::connect()?;
    let found = scan(app.as_deref(), detector().as_ref())?;
    if command == "targets" {
        return save(&found, &out);
    }
    let target = pick(&found.targets, &wanted)
        .ok_or_else(|| anyhow!("nothing called {wanted:?} in {}", found.app))?;
    point(target, say.as_deref().unwrap_or(&target.name), limit)
}

/// Keeps what was heard and picked in ~/Library/Logs/Wherezit.log, starting over each time.
fn log_to_file() {
    unsafe extern "C" {
        fn dup2(from: i32, to: i32) -> i32;
    }
    let Some(home) = std::env::home_dir() else { return };
    if let Ok(file) = std::fs::File::create(home.join("Library/Logs/Wherezit.log")) {
        for output in [1, 2] {
            unsafe { dup2(file.as_raw_fd(), output) };
        }
    }
}

fn save(found: &Snapshot, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let name = found.app.replace([' ', '/'], "-").to_lowercase();
    found.save(&out.join(&name))?;
    let path = out.join(name + "-numbered.png");
    let dot = (found.scale.round() as i64).max(1);
    draw::numbered(found, found.targets.iter(), dot)?.save(&path)?;
    println!("saved {}", path.display());
    Ok(())
}

fn point(target: &Target, caption: &str, limit: Duration) -> Result<()> {
    println!("pointing at {} {:?} {:?}", target.id, target.name, target.rect);
    match Overlay::arrow(&target.rect, caption)?.wait(&target.rect, limit) {
        Outcome::Clicked => println!("clicked"),
        Outcome::TimedOut => println!("timed out"),
    }
    Ok(())
}
