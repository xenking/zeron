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
        wav16(&data, self.rate)
    }
}

// The Harness accepts mono PCM16 WAV. Streaming providers such as Soniox
// require a 16 kHz clock even on a 44.1/48 kHz recording device.
pub(crate) fn wav16(data: &[i16], rate: u32) -> Result<Vec<u8>> {
    const OUTPUT: usize = 16_000;
    ensure!((8_000..=384_000).contains(&rate), "Unsupported sample rate");
    let rate = rate as usize;
    let frames = data.len() * OUTPUT / rate;
    ensure!(
        (1..=OUTPUT * 60).contains(&frames),
        "Invalid recording length"
    );
    let mut buf = Cursor::new(Vec::with_capacity(44 + frames * 2));
    let mut output = hound::WavWriter::new(
        &mut buf,
        hound::WavSpec {
            channels: 1,
            sample_rate: OUTPUT as u32,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    // Integrate over each output interval. Integer time units keep non-
    // integer ratios aligned, without accumulating per-frame rounding.
    for n in 0..frames {
        let mut start = n * rate;
        let end = start + rate;
        let mut sum = 0i64;
        while start < end {
            let index = start / OUTPUT;
            let stop = end.min((index + 1) * OUTPUT);
            sum += i64::from(data[index]) * (stop - start) as i64;
            start = stop;
        }
        output.write_sample((sum / rate as i64) as i16)?;
    }
    output.finalize()?;
    Ok(buf.into_inner())
}

#[derive(Clone, serde::Serialize)]
pub struct Settings {
    pub backend: String,
    pub superwhisper: bool,
    pub bridge: bool,
}

fn selected(file: &toml_edit::DocumentMut) -> &str {
    file.get("dictation")
        .and_then(|d| d.get("backend"))
        .and_then(toml_edit::Item::as_str)
        .unwrap_or("auto")
}

// Keep comments and unrelated tables. A custom endpoint needs manual review
// before switching providers, since credentials must not follow it.
fn updated(source: &str, expected: &str, backend: &str) -> Result<String> {
    use toml_edit::{DocumentMut, Item, Table, Value};
    ensure!(
        matches!(
            backend,
            "auto" | "soniox" | "subscription" | "nari" | "elevenlabs"
        ),
        "Unsupported backend"
    );
    let mut doc = source.parse::<DocumentMut>()?;
    ensure!(selected(&doc) == expected, "Voice settings changed");
    if !doc.contains_key("dictation") {
        doc["dictation"] = Item::Table(Table::new());
    }
    let section = doc["dictation"]
        .as_table_mut()
        .context("Invalid voice settings")?;
    ensure!(
        section
            .get("base_url")
            .and_then(Item::as_str)
            .unwrap_or_default()
            .trim()
            .is_empty(),
        "Review the custom endpoint first"
    );
    for (key, text) in [("backend", backend), ("model", "")] {
        if let Some(item) = section.get_mut(key) {
            ensure!(item.is_str(), "Invalid provider or model");
            let mut next = Value::from(text);
            *next.decor_mut() = item.as_value().context("Invalid provider")?.decor().clone();
            *item = Item::Value(next);
        } else if key == "backend" {
            section.insert(key, toml_edit::value(text));
        }
    }
    Ok(doc.to_string())
}

pub fn settings(
    backend: Option<String>,
    expected: Option<String>,
) -> std::result::Result<Settings, String> {
    use jcode_base::config::Config;
    use std::io::{Read, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let load = || -> Result<Settings> {
        let path = Config::path().context("No Jcode home")?;
        let dir = path.parent().context("No Jcode home")?;
        let owner = rustix::process::geteuid().as_raw();
        let meta = dir.symlink_metadata()?;
        ensure!(
            meta.is_dir() && meta.uid() == owner && meta.mode() & 0o022 == 0,
            "Invalid owner"
        );
        let read = || -> Result<Option<String>> {
            let f = match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
            {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            let meta = f.metadata()?;
            ensure!(
                meta.is_file() && meta.uid() == owner && meta.len() <= 2_097_152,
                "Unsafe config"
            );
            let mut raw = String::new();
            f.take(2_097_153).read_to_string(&mut raw)?;
            ensure!(raw.len() <= 2_097_152, "Config too large");
            Ok(Some(raw))
        };
        let original = read()?;
        let raw = original.as_deref().unwrap_or_default();
        let mut current = selected(&raw.parse::<toml_edit::DocumentMut>()?).to_owned();
        if let Some(next) = backend
            && current != next
        {
            let new = updated(
                raw,
                expected
                    .as_deref()
                    .context("Choose a saved backend first")?,
                &next,
            )?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(new.as_bytes())?;
            temp.as_file().sync_all()?;
            ensure!(read()? == original, "Config changed");
            if original.is_none() {
                temp.persist_noclobber(&path)?;
            } else {
                temp.persist(&path)?;
            }
            Config::invalidate_cache();
            current = next;
        }
        Ok(Settings {
            backend: current,
            superwhisper: std::path::Path::new("/Applications/superwhisper.app").is_dir(),
            bridge: dir
                .join("bin/superwhisper-dictate.sh")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.uid() == owner && m.mode() & 0o122 == 0o100),
        })
    };
    load().map_err(|_| "Cannot read or save voice settings. Check the local owner, custom endpoint and current provider.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soniox_receives_monophonic_pcm_at_16khz_even_for_fractional_device_rates() {
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let bytes = wav16(&vec![5_123; rate], rate as u32).unwrap();
            let mut wav = hound::WavReader::new(Cursor::new(bytes)).unwrap();
            assert_eq!(wav.spec().sample_rate, 16_000);
            assert_eq!(wav.spec().channels, 1);
            assert_eq!(wav.spec().bits_per_sample, 16);
            assert_eq!(wav.duration(), 16_000);
            assert!(wav.samples::<i16>().all(|s| s.unwrap() == 5_123));
        }
        assert!(wav16(&[], 44_100).is_err());
    }

    #[test]
    fn provider_switch_preserves_private_config_and_declines_stale_or_custom_endpoints() {
        let initial = "[theme]\nname='blue'\n[dictation]\nbackend='nari' # keep\nmodel='old'\n";
        let next = updated(initial, "nari", "soniox").unwrap();
        assert!(next.contains("[theme]\nname='blue'"));
        assert!(next.contains("# keep"));
        let parsed = next.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(selected(&parsed), "soniox");
        assert_eq!(parsed["dictation"]["model"].as_str(), Some(""));
        assert!(updated(&next, "nari", "soniox").is_err());
        assert!(updated(&format!("{initial}base_url='custom'"), "nari", "soniox").is_err());
        assert!(updated(initial, "nari", "command").is_err());
    }
}
