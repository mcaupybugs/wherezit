//! Keeps one copy running. macOS never delivers screenshots to a second copy of the same program.
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

const CLOSES: Duration = Duration::from_secs(5);

/// Closes the copy that is already running, if any, and takes its place for as long
/// as the returned file is kept.
pub fn take_over() -> Result<File> {
    take(&std::env::temp_dir().join("wherezit.lock"))
}

fn take(path: &std::path::Path) -> Result<File> {
    let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    if file.try_lock().is_err() {
        // Whoever holds the lock wrote its process number, so this can't be some other program.
        let mut pid = String::new();
        file.read_to_string(&mut pid)?;
        let pid: u32 = pid.trim().parse().context("another copy of Wherezit is starting, try again")?;
        println!("closing the copy that was already running ({pid})");
        Command::new("/bin/kill").arg(pid.to_string()).status()?;
        let start = Instant::now();
        while file.try_lock().is_err() {
            if start.elapsed() > CLOSES {
                bail!("another copy of Wherezit is still running ({pid}), close it first");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    file.set_len(0)?;
    file.rewind()?;
    write!(file, "{}", std::process::id())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_names_its_owner_and_is_released() {
        let path = std::env::temp_dir().join(format!("wherezit-test-{}", std::process::id()));
        let first = take(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), std::process::id().to_string());
        assert!(File::open(&path).unwrap().try_lock().is_err());
        drop(first);
        assert!(take(&path).is_ok());
        std::fs::remove_file(&path).unwrap();
    }
}
