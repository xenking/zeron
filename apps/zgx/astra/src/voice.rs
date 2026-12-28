//! User-initiated capture. Only an explicit finish sends audio to the selected Harness.
use anyhow::{Context, Result, ensure};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct Recording {
    stream: cpal::Stream,
    data: Arc<Mutex<Vec<i16>>>,
    rate: u32,
    failed: Arc<AtomicBool>,
}

impl Recording {
    pub fn start() -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No microphone")?;
        let config = device.default_input_config()?;
        let rate = config.sample_rate();
        let channels = config.channels() as usize;
        ensure!(channels > 0 && rate > 0, "Unsupported microphone");
        let limit = rate as usize * 60;
        let data = Arc::new(Mutex::new(Vec::with_capacity(limit)));
        let buffer = data.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let failure = failed.clone();
        let stream = device.build_input_stream(
            &config.config(),
            move |frames: &[f32], _| {
                if let Ok(mut samples) = buffer.try_lock() {
                    for frame in frames.chunks_exact(channels) {
                        if samples.len() == limit {
                            break;
                        }
                        let mono = frame.iter().sum::<f32>() / channels as f32;
                        samples.push((mono.clamp(-1., 1.) * i16::MAX as f32) as i16);
                    }
                }
            },
            move |_| failure.store(true, Ordering::Release),
            None,
        )?;
        stream.play()?;
        Ok(Self {
            stream,
            data,
            rate,
            failed,
        })
    }
    pub fn finish(self) -> Result<Vec<u8>> {
        drop(self.stream);
        ensure!(
            !self.failed.load(Ordering::Acquire),
            "Audio input disconnected"
        );
        let data = self
            .data
            .lock()
            .map_err(|_| anyhow::anyhow!("Audio input failed"))?;
        ensure!(!data.is_empty(), "No audio captured");
        let mut buf = Cursor::new(Vec::new());
        let mut output = hound::WavWriter::new(
            &mut buf,
            hound::WavSpec {
                channels: 1,
                sample_rate: self.rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for &sample in data.iter() {
            output.write_sample(sample)?;
        }
        output.finalize()?;
        Ok(buf.into_inner())
    }
}
