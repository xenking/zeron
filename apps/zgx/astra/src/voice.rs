//! Capture only after an explicit gesture. WAV stays on this machine until
//! Finish. A separately requested live stream belongs to one connected host.
use anyhow::{Context, Result, ensure};
#[cfg(not(test))]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    io::Cursor,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI16, AtomicUsize, Ordering},
        mpsc::Receiver,
    },
};

mod live;
const RATE: usize = 16_000;
const LEVEL: usize = RATE * 60 / 1_000;
const HISTORY: usize = 48;
pub(crate) use jcode_sdk::api::TRANSCRIBE_STREAM_CAPABILITY as STREAM;
pub(crate) type Transcript = Receiver<std::result::Result<String, String>>;

// A remote provider or bridge may include account or request details in an
// error. Only use known Jcode reasons to choose fixed, actionable UI copy.
pub(crate) fn transcription_error(error: jcode_sdk::Error) -> String {
    use jcode_sdk::{ErrorKind as Kind, api::ErrorCode as Code};
    let reason = error.message.as_str();
    match error.kind {
        Kind::Harness(Code::TranscriptionTimeout) | Kind::Timeout => {
            "Transcription timed out. Check the connection."
        }
        Kind::Harness(Code::TranscriptionNotConfigured)
            if reason.starts_with("No Jcode account") =>
        {
            "No Jcode account server is configured. Check the host’s voice settings."
        }
        Kind::Harness(Code::TranscriptionNotConfigured) => {
            "The dictation service needs setup on the Jcode host."
        }
        Kind::Harness(Code::TranscriptionUnavailable)
            if reason.starts_with("Sign in to your Jcode account") =>
        {
            "This host needs a signed-in Jcode account."
        }
        Kind::Harness(Code::TranscriptionUnavailable)
            if reason.starts_with("Transcription is not available on this Jcode account") =>
        {
            "This Jcode account or server doesn’t support dictation. Choose another service."
        }
        Kind::Harness(Code::TranscriptionUnavailable)
            if reason.starts_with("Could not reach the voice service") =>
        {
            "The host can’t reach the voice service. Check its connection."
        }
        Kind::Harness(Code::TranscriptionUnavailable)
            if reason.starts_with("The voice service is busy") =>
        {
            "The voice service is busy. Wait a moment."
        }
        Kind::Harness(Code::AudioTooLarge) => "The recording was too long. Try a shorter clip.",
        Kind::Harness(Code::InvalidRequest)
            if reason.starts_with("A transcription is already running") =>
        {
            "This host is still processing a recording. Wait a moment."
        }
        Kind::Disconnected | Kind::Transport => "The voice host disconnected. Reconnect to Jcode.",
        _ => "Dictation failed. Check the voice service on the Jcode host.",
    }
    .into()
}

pub(crate) enum Clip {
    Wav(Vec<u8>),
    Live(Transcript),
}

// One callback writes immutable PCM in order. Readers consume only the
// published prefix. No locks, allocations or network work on the audio thread.
struct Audio {
    data: Box<[AtomicI16]>,
    len: AtomicUsize,
    failed: AtomicBool,
}

impl Audio {
    fn new() -> Self {
        Self {
            data: (0..RATE * 60).map(|_| AtomicI16::new(0)).collect(),
            len: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
        }
    }
    fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }
    fn samples(&self, range: std::ops::Range<usize>) -> impl ExactSizeIterator<Item = i16> + '_ {
        self.data[range].iter().map(|s| s.load(Ordering::Relaxed))
    }
    fn capture(&self, clock: &mut Clock, frames: &[f32], channels: usize) {
        let mut n = self.len.load(Ordering::Relaxed);
        for frame in frames.chunks_exact(channels) {
            if n == self.data.len() {
                break;
            }
            let mono = frame.iter().sum::<f32>() / channels as f32;
            clock.feed((mono.clamp(-1., 1.) * i16::MAX as f32) as i16, |v| {
                if let Some(sample) = self.data.get(n) {
                    sample.store(v, Ordering::Relaxed);
                    n += 1;
                }
            });
        }
        self.len.store(n, Ordering::Release);
    }
}

// Integrate over output intervals. Carry a fractional input frame over
// callback boundaries (in particular for 44.1 kHz), even when streaming.
struct Clock {
    rate: u32,
    left: u32,
    sum: i64,
}

impl Clock {
    fn new(rate: u32) -> Result<Self> {
        ensure!((8_000..=384_000).contains(&rate), "Unsupported sample rate");
        Ok(Self {
            rate,
            left: rate,
            sum: 0,
        })
    }
    fn feed(&mut self, sample: i16, mut emit: impl FnMut(i16)) {
        let mut ticks = RATE as u32;
        while ticks != 0 {
            let take = ticks.min(self.left);
            self.sum += i64::from(sample) * i64::from(take);
            ticks -= take;
            self.left -= take;
            if self.left == 0 {
                emit((self.sum / i64::from(self.rate)) as i16);
                self.sum = 0;
                self.left = self.rate;
            }
        }
    }
}

#[derive(Default)]
struct Meter {
    frame: usize,
    levels: Vec<f32>,
    peak: f32,
    partial: String,
}

impl Meter {
    fn level(&mut self, rms: f32) -> f32 {
        // Scale the display only. Follow a new peak immediately and let a
        // loud syllable fade by half in about a second (60 ms per bar).
        // A quiet room must not become full scale during a pause.
        const QUIET: f32 = 0.002;
        self.peak = rms.max(self.peak * 0.96).max(0.016);
        ((rms - QUIET).max(0.) / (self.peak - QUIET)).sqrt()
    }

    fn update(&mut self, audio: &Audio) -> bool {
        let end = audio.len() / LEVEL;
        if end == self.frame {
            return false;
        }
        let first = self.frame.max(end.saturating_sub(HISTORY));
        let drop = (self.levels.len() + end - first).saturating_sub(HISTORY);
        self.levels.drain(..drop);
        for i in first..end {
            let energy: f32 = audio
                .samples(i * LEVEL..(i + 1) * LEVEL)
                .map(|v| (v as f32 / 32768.).powi(2))
                .sum();
            let level = self.level((energy / LEVEL as f32).sqrt());
            self.levels.push(level);
        }
        self.frame = end;
        true
    }
}

pub struct Recording {
    // On cancellation disconnect the worker before waiting on CoreAudio.
    live: Option<live::Session>,
    stream: Option<cpal::Stream>,
    audio: Arc<Audio>,
    meter: Meter,
    pub owner: String,
}

impl Recording {
    #[cfg(test)]
    pub(crate) fn fixture(owner: String, partial: &str) -> Self {
        let audio = Arc::new(Audio::new());
        audio.capture(&mut Clock::new(RATE as u32).unwrap(), &[0.25; LEVEL], 1);
        Self {
            stream: None,
            audio,
            live: None,
            owner,
            meter: Meter {
                partial: partial.into(),
                ..Default::default()
            },
        }
    }

    #[cfg(not(test))]
    fn input(audio: &Arc<Audio>) -> Result<Option<cpal::Stream>> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No microphone")?;
        let config = device.default_input_config()?;
        let mut clock = Clock::new(config.sample_rate())?;
        let channels = config.channels() as usize;
        ensure!(channels > 0, "Unsupported microphone");
        let buffer = audio.clone();
        let failure = audio.clone();
        let stream = device.build_input_stream(
            &config.config(),
            move |frames: &[f32], _| buffer.capture(&mut clock, frames, channels),
            move |_| failure.failed.store(true, Ordering::Release),
            None,
        )?;
        stream.play()?;
        Ok(Some(stream))
    }

    // A test window can never open the machine's microphone. The paired
    // acceptance fixture feeds the same resampler and streaming worker.
    #[cfg(test)]
    fn input(_: &Arc<Audio>) -> Result<Option<cpal::Stream>> {
        ensure!(
            std::env::var("JCODE_TEST_SESSION").as_deref() == Ok("1"),
            "Test audio requires an isolated session"
        );
        Ok(None)
    }

    #[cfg(test)]
    pub(crate) fn feed_pcm(&mut self, frames: &[f32]) {
        self.audio
            .capture(&mut Clock::new(48_000).unwrap(), frames, 1);
    }

    pub fn start(
        owner: String,
        client: Option<impl FnOnce() -> Option<jcode_sdk::JcodeClient> + Send + 'static>,
    ) -> Result<Self> {
        let audio = Arc::new(Audio::new());
        let stream = Self::input(&audio)?;
        let live = client
            .map(|client| live::Session::start(client, audio.clone()))
            .transpose()?;
        Ok(Self {
            stream,
            audio,
            live,
            meter: Meter::default(),
            owner,
        })
    }
    pub fn at_limit(&self) -> bool {
        self.audio.len() == self.audio.data.len()
    }
    /// Only a live stream may be finalized automatically. The WAV path
    /// keeps its audio local until the user explicitly chooses Finish.
    pub fn health(&mut self) -> std::result::Result<bool, String> {
        if self.audio.failed.load(Ordering::Acquire) {
            return Err("Audio input disconnected.".into());
        }
        let full = self.at_limit();
        if full {
            self.stream.take(); // Stop the device at the existing one-minute limit.
        }
        if let Some(live) = &self.live {
            live.health()?;
        }
        Ok(full && self.live.is_some())
    }
    pub fn preview(&mut self) -> Option<(&[f32], &str)> {
        let changed = self.meter.update(&self.audio);
        let partial = self.live.as_ref().and_then(|v| v.take_partial());
        if let Some(next) = partial {
            self.meter.partial = next;
        } else if !changed {
            return None;
        }
        Some((&self.meter.levels, &self.meter.partial))
    }
    pub fn finish(mut self) -> Result<Clip> {
        self.stream.take();
        ensure!(
            !self.audio.failed.load(Ordering::Acquire),
            "Audio input disconnected"
        );
        let n = self.audio.len();
        ensure!(n > 0, "No audio captured");
        if let Some(live) = self.live {
            return Ok(Clip::Live(live.finish()));
        }
        Ok(Clip::Wav(wav(self.audio.samples(0..n))?))
    }
}

#[cfg(test)]
pub(crate) fn wav16(data: &[i16], rate: u32) -> Result<Vec<u8>> {
    let mut clock = Clock::new(rate)?;
    let mut samples = Vec::new();
    for &sample in data {
        clock.feed(sample, |v| samples.push(v));
    }
    wav(samples.into_iter())
}

fn wav(data: impl ExactSizeIterator<Item = i16>) -> Result<Vec<u8>> {
    let frames = data.len();
    ensure!(
        (1..=RATE * 60).contains(&frames),
        "Invalid recording length"
    );
    let mut buf = Cursor::new(Vec::with_capacity(44 + frames * 2));
    let mut output = hound::WavWriter::new(
        &mut buf,
        hound::WavSpec {
            channels: 1,
            sample_rate: RATE as u32,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for sample in data {
        output.write_sample(sample)?;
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
    fn levels_follow_mono_energy_and_keep_the_last_48_completed_windows() {
        let audio = Audio::new();
        let mut clock = Clock::new(44_100).unwrap();
        let mut meter = Meter::default();
        // Opposite stereo channels cancel. Blocks deliberately split across
        // callback boundaries must still generate exactly 16 kHz.
        for chunk in [1.0_f32, -1.0].repeat(44_100).chunks(254) {
            audio.capture(&mut clock, chunk, 2);
        }
        assert_eq!(audio.len(), RATE);
        assert!(meter.update(&audio));
        assert!(meter.levels.iter().all(|v| *v == 0.0));
        assert!(!meter.update(&audio));
        audio.capture(&mut clock, &vec![0.25; 44_100 * 3], 1);
        // Four seconds end mid-window. Give the clipped signal one entire
        // 60 ms window after the mixed window at the boundary.
        audio.capture(&mut clock, &vec![2.0; 44_100 * 12 / 100], 1);
        assert!(meter.update(&audio));
        assert_eq!(meter.levels.len(), HISTORY);
        assert!(meter.levels.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(meter.levels[0] > 0.99);
        assert!(meter.levels[HISTORY - 1] > 0.99);
        assert_eq!(audio.len(), 4 * RATE + 2 * LEVEL);
    }

    #[test]
    fn voice_meter_follows_quiet_speech_without_amplifying_pauses() {
        let mut quiet = Meter::default();
        let mut loud = Meter::default();
        for sample in [0.2, 0.08, 0.15, 0., 0.1, 0.19] {
            let a = loud.level(sample);
            let b = quiet.level(sample / 10.);
            assert!((a - b).abs() < 0.1, "loud {a} quiet {b}");
        }
        for _ in 0..120 {
            assert_eq!(loud.level(0.001), 0.);
            assert_eq!(quiet.level(0.), 0.);
        }
        assert!(loud.level(0.012) > 0.8);
        assert_eq!(quiet.level(1.), 1.);
        assert_eq!(quiet.level(0.), 0.);
    }

    #[test]
    fn offline_preview_never_alters_the_captured_waveform() {
        let mut capture = Recording::fixture("draft".into(), "");
        assert_eq!(capture.preview().unwrap().0.len(), 1);
        assert!(capture.preview().is_none());
        let Clip::Wav(bytes) = capture.finish().unwrap() else {
            panic!()
        };
        let mut wav = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(wav.duration() as usize, LEVEL);
        assert!(wav.samples::<i16>().all(|v| v.unwrap() == 8191));
    }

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
    fn account_dictation_preserves_other_settings_and_never_implies_a_subscription() {
        let initial = "[dictation]\nmodel='old'\n[theme]\nname='blue'\n";
        assert_eq!(selected(&initial.parse().unwrap()), "auto");
        let next = updated(initial, "auto", "subscription").unwrap();
        let parsed = next.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(selected(&parsed), "subscription");
        assert_eq!(parsed["dictation"]["model"].as_str(), Some(""));
        assert_eq!(parsed["theme"]["name"].as_str(), Some("blue"));
        assert!(updated(&next, "auto", "soniox").is_err());
        assert!(updated(initial, "auto", "jcode").is_err());
        let reset = updated(&next, "subscription", "auto").unwrap();
        assert_eq!(selected(&reset.parse().unwrap()), "auto");
    }

    #[test]
    fn account_dictation_reports_safe_recovery_without_provider_payloads() {
        use jcode_sdk::{Error, ErrorKind, api::ErrorCode::*};
        for (code, message, expected) in [
            (
                TranscriptionUnavailable,
                "Sign in to your Jcode account",
                "signed-in Jcode account",
            ),
            (
                TranscriptionUnavailable,
                "The voice service is busy",
                "busy",
            ),
            (TranscriptionTimeout, "", "timed out"),
            (
                TranscriptionNotConfigured,
                "No Jcode account server is configured",
                "No Jcode account",
            ),
            (
                TranscriptionNotConfigured,
                "Add a Soniox API key",
                "needs setup",
            ),
            (
                TranscriptionUnavailable,
                "unexpected service reply",
                "Check the voice service",
            ),
        ] {
            let result = transcription_error(Error::new(
                ErrorKind::Harness(code),
                format!("{message} secret provider payload"),
            ));
            assert!(result.contains(expected), "{result}");
            assert!(!result.contains("secret"));
        }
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
