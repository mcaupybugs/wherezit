//! Prints what the speech model hears in WAV files: cargo run --release --example hear -- FILE.wav…
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use wherezit::models::SPEECH;
use wherezit::voice::{SpeechToText, to_mono_16k};

fn main() -> Result<()> {
    let mut speech = SpeechToText::load(&SPEECH.path())?;
    for file in std::env::args().skip(1) {
        let mut reader = hound::WavReader::open(Path::new(&file))?;
        let spec = reader.spec();
        let samples: Vec<f32> =
            reader.samples::<i16>().map(|s| s.map(|s| s as f32 / 32768.0)).collect::<Result<_, _>>()?;
        let audio = to_mono_16k(&samples, spec.channels as usize, spec.sample_rate);
        let start = Instant::now();
        let text = speech.hear(&audio)?;
        println!("{:>5} ms  {text:?}", start.elapsed().as_millis());
    }
    Ok(())
}
