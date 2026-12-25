//! Hears a question: records the microphone and turns speech into text. From tazyy.
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, ensure};
use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use transcribe_cpp::{Model, RunOptions, Session};

const RATE: usize = 16_000;
const SHORTEST: usize = RATE * 3 / 10;
const LONGEST: usize = RATE * 30;
const QUIETEST: f32 = 0.01;

pub struct Recorder {
    stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    channels: usize,
    rate: u32,
}

impl Recorder {
    pub fn start() -> Result<Self> {
        let device = cpal::default_host().default_input_device().context("no microphone found")?;
        let config = device.default_input_config()?;
        ensure!(
            config.sample_format() == SampleFormat::F32,
            "unsupported microphone format: {:?}",
            config.sample_format()
        );
        let (channels, rate) = (config.channels() as usize, config.sample_rate());
        let samples = Arc::new(Mutex::new(Vec::new()));
        let sink = samples.clone();
        let stream = device.build_input_stream(
            config.into(),
            move |data: &[f32], _: &_| sink.lock().unwrap().extend_from_slice(data),
            |error| eprintln!("microphone error: {error}"),
            None,
        )?;
        stream.play()?;
        Ok(Self { stream, samples, channels, rate })
    }

    pub fn stop(self) -> Vec<f32> {
        drop(self.stream);
        to_mono_16k(&self.samples.lock().unwrap(), self.channels, self.rate)
    }
}

pub fn to_mono_16k(input: &[f32], channels: usize, rate: u32) -> Vec<f32> {
    let mono: Vec<f32> = input
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    let step = rate as f64 / RATE as f64;
    (0..(mono.len() as f64 / step) as usize)
        .map(|i| {
            let start = (i as f64 * step) as usize;
            let end = (((i + 1) as f64 * step) as usize).clamp(start + 1, mono.len().max(start + 1));
            mono[start..end].iter().sum::<f32>() / (end - start) as f32
        })
        .collect()
}

pub struct SpeechToText(Session);

impl SpeechToText {
    pub fn load(path: &Path) -> Result<Self> {
        transcribe_cpp::disable_logging();
        let mut session = Model::load(path)
            .with_context(|| format!("could not load {}", path.display()))?
            .session()?;
        // The first run prepares the GPU, so do it now instead of on real speech.
        session.run(&vec![0.0; RATE], &RunOptions::default())?;
        Ok(Self(session))
    }

    /// Returns nothing for silence and accidental taps. Only the first 30 seconds count.
    pub fn hear(&mut self, audio: &[f32]) -> Result<Option<String>> {
        let loudest = audio.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
        if audio.len() < SHORTEST || loudest < QUIETEST {
            return Ok(None);
        }
        let audio = &audio[..audio.len().min(LONGEST)];
        let text = self.0.run(audio, &RunOptions::default())?.text.trim().to_string();
        Ok(Some(text).filter(|t| t.chars().any(char::is_alphanumeric)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_microphone_becomes_mono_16k() {
        let out = to_mono_16k(&vec![0.5; 48_000 * 2], 2, 48_000);
        assert_eq!(out.len(), RATE);
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-6));
        assert_eq!(to_mono_16k(&vec![0.1; 44_100], 1, 44_100).len(), RATE);
        assert!(to_mono_16k(&[], 1, 48_000).is_empty());
    }
}
