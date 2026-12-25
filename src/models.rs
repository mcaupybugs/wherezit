//! The two models Wherezit downloads, and where they live.
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub struct Model {
    file: &'static str,
    url: &'static str,
    sha256: &'static str,
    size: u64,
}

/// Turns speech into text.
pub const SPEECH: Model = Model {
    file: "parakeet-unified-en-0.6b-Q4_K_M.gguf",
    url: "https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/843b1b175ace04f5a89d379c79e2518c0d065b25/parakeet-unified-en-0.6b-Q4_K_M.gguf",
    sha256: "a8bf3de2b393bd14ead5a858c3748d5e3b07a20fdeabdd3b498fba4f463fa929",
    size: 477_274_496,
};

/// Picks what to click.
pub const LANGUAGE: Model = Model {
    file: "Qwen3.5-4B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
    sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
    size: 2_740_937_888,
};

const ALL: [&Model; 2] = [&SPEECH, &LANGUAGE];

static RUNNING: AtomicBool = AtomicBool::new(false);
static DONE: AtomicU64 = AtomicU64::new(0);
static ERROR: Mutex<Option<String>> = Mutex::new(None);

/// `WHEREZIT_MODELS`, or a folder of the app's own.
pub fn folder() -> PathBuf {
    match std::env::var_os("WHEREZIT_MODELS") {
        Some(folder) => folder.into(),
        None => std::env::home_dir()
            .unwrap_or_default()
            .join("Library/Application Support/com.mcaupybugs.wherezit/models"),
    }
}

impl Model {
    pub fn path(&self) -> PathBuf {
        folder().join(self.file)
    }

    fn installed(&self) -> bool {
        fs::metadata(self.path()).is_ok_and(|file| file.len() == self.size)
    }
}

pub fn installed() -> bool {
    ALL.iter().all(|model| model.installed())
}

#[derive(Debug, PartialEq)]
pub enum Progress {
    Missing,
    /// How much is there, from 0 to 100.
    Running(u64),
    Failed(String),
    Installed,
}

pub fn progress() -> Progress {
    if RUNNING.load(Ordering::SeqCst) {
        let total: u64 = ALL.iter().map(|model| model.size).sum();
        // The last step is checking the files, so it only reads 100 when that's over.
        return Progress::Running((DONE.load(Ordering::Relaxed) * 100 / total).min(99));
    }
    if installed() {
        return Progress::Installed;
    }
    ERROR.lock().unwrap().clone().map_or(Progress::Missing, Progress::Failed)
}

/// Fetches what is missing, in the background.
pub fn download() {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    *ERROR.lock().unwrap() = None;
    DONE.store(0, Ordering::Relaxed);
    std::thread::spawn(|| {
        for model in ALL {
            let before = DONE.load(Ordering::Relaxed);
            let result = if model.installed() { Ok(()) } else { fetch(model, &model.path(), before) };
            if let Err(error) = result {
                eprintln!("download failed: {error:#}");
                *ERROR.lock().unwrap() = Some(error.to_string());
                break;
            }
            DONE.store(before + model.size, Ordering::Relaxed);
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

/// Resumes where an earlier attempt stopped.
fn fetch(model: &Model, path: &Path, before: u64) -> Result<()> {
    fs::create_dir_all(path.parent().context("no folder")?)?;
    let part = path.with_extension("part");
    let mut have = fs::metadata(&part).map_or(0, |file| file.len());
    if have > model.size {
        fs::remove_file(&part)?;
        have = 0;
    }
    if have < model.size {
        let response = ureq::get(model.url)
            .header("Range", format!("bytes={have}-"))
            .call()
            .context("Couldn't reach the download server")?;
        if response.status() != 206 {
            have = 0;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(&part)?;
        DONE.store(before + have, Ordering::Relaxed);
        let mut body = response.into_body().into_reader();
        let mut buffer = vec![0; 1 << 20];
        loop {
            let read = body.read(&mut buffer).context("The download was interrupted")?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read]).context("Couldn't save the model. Is the disk full?")?;
            DONE.fetch_add(read as u64, Ordering::Relaxed);
        }
    }
    if fs::metadata(&part)?.len() < model.size {
        bail!("The download was interrupted");
    }
    if hash(&part)? != model.sha256 {
        fs::remove_file(&part)?;
        bail!("The download was damaged");
    }
    fs::rename(&part, path)?;
    Ok(())
}

fn hash(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_files() {
        let path = std::env::temp_dir().join(format!("wherezit-hash-{}", std::process::id()));
        fs::write(&path, "abc").unwrap();
        let sum = hash(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(sum, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Needs the internet: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn resumes_a_download_and_rejects_a_damaged_one() {
        let small = |sha256| Model {
            file: "small",
            url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/.gitattributes",
            sha256,
            size: 0,
        };
        let path = std::env::temp_dir().join(format!("wherezit-small-{}", std::process::id()));
        let whole = ureq::get(small("").url).call().unwrap().into_body().read_to_vec().unwrap();
        fs::write(&path, &whole).unwrap();
        let sum: &'static str = hash(&path).unwrap().leak();
        fs::write(path.with_extension("part"), &whole[..100]).unwrap();
        let size = whole.len() as u64;
        fetch(&Model { size, ..small(sum) }, &path, 0).unwrap();
        assert_eq!(fs::read(&path).unwrap(), whole);
        assert!(fetch(&Model { size, ..small("wrong") }, &path, 0).is_err());
        assert!(!path.with_extension("part").exists());
        fs::remove_file(&path).unwrap();
    }
}
