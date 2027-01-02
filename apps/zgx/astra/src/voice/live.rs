//! The recording owns this worker. Dropping the Finish sender means cancel,
//! including when a pane closes, disconnects, or changes ownership.
use super::{Arc, Audio, LEVEL, Ordering, Result, Transcript};
use std::{
    sync::{
        Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    time::Duration,
};

const ERROR: &str = "Live dictation stopped. Check the selected voice host.";
const BLOCK: usize = 2 * LEVEL; // 120 ms at 16 kHz
const MAX_TEXT: usize = 64 * 1024;

pub(super) struct Session {
    finish: SyncSender<()>,
    result: Transcript,
    partial: Arc<Mutex<Option<String>>>,
}

impl Session {
    pub fn start(
        connect: impl FnOnce() -> Option<jcode_sdk::JcodeClient> + Send + 'static,
        audio: Arc<Audio>,
    ) -> Result<Self> {
        let (finish, stop) = mpsc::sync_channel(1);
        let (tx, result) = mpsc::sync_channel(1);
        let partial = Arc::new(Mutex::new(None));
        let latest = partial.clone();
        std::thread::Builder::new()
            .name("zeron-live-dictation".into())
            .spawn(move || {
                let outcome = connect().and_then(|client| {
                    // A slow private handshake may outlive the recording. A
                    // queued Finish still owns its audio, a dropped sender does not.
                    let finishing = match stop.try_recv() {
                        Err(mpsc::TryRecvError::Disconnected) => return None,
                        Err(mpsc::TryRecvError::Empty) => false,
                        Ok(()) => true,
                    };
                    if audio.failed.load(Ordering::Acquire) {
                        return None;
                    }
                    let mut stream = client.transcribe_stream_start().ok()?;
                    if pump(&audio, &stop, &latest, &mut stream, finishing) {
                        stream.finish().ok().filter(|text| text.len() <= MAX_TEXT)
                    } else {
                        let _ = stream.cancel();
                        None
                    }
                });
                // Provider diagnostics may contain personal data. Never publish
                // them, retry a chunk, or submit the same audio as a WAV.
                let _ = tx.send(outcome.ok_or_else(|| ERROR.to_owned()));
            })?;
        Ok(Self {
            finish,
            result,
            partial,
        })
    }

    pub fn health(&self) -> std::result::Result<(), String> {
        match self.result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Ok(()),
            _ => Err(ERROR.into()),
        }
    }

    pub fn take_partial(&self) -> Option<String> {
        self.partial.try_lock().ok()?.take()
    }

    pub fn finish(self) -> Transcript {
        let _ = self.finish.send(());
        self.result
    }
}

// Only an explicit Finish flushes a short final chunk. The capture buffer
// itself is the bounded queue, so a slow provider never blocks a device or
// queues a second copy of the recording on the UI thread.
fn pump(
    audio: &Audio,
    stop: &Receiver<()>,
    latest: &Mutex<Option<String>>,
    stream: &mut jcode_sdk::TranscriptionStream,
    mut finishing: bool,
) -> bool {
    let mut at = 0;
    let mut block = Vec::with_capacity(BLOCK);
    loop {
        if !finishing {
            let wait = if audio.len() >= at + BLOCK {
                Duration::ZERO
            } else {
                Duration::from_millis(30)
            };
            match stop.recv_timeout(wait) {
                Ok(()) => finishing = true,
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) => (),
            }
        }
        if audio.failed.load(Ordering::Acquire) {
            return false;
        }
        let end = audio.len().min(at + BLOCK);
        if !finishing && end - at < BLOCK {
            continue;
        }
        if at == end {
            return finishing && at != 0;
        }
        block.clear();
        block.extend(audio.samples(at..end));
        match stream.push(&block) {
            Ok(Some(text)) if text.len() <= MAX_TEXT => {
                if let Ok(mut slot) = latest.lock() {
                    *slot = Some(text);
                }
            }
            Ok(None) => (),
            _ => return false,
        }
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::{Clock, STREAM};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use jcode_sdk::{ConnectOptions, JcodeClient};
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        thread,
        time::Instant,
    };

    // The real SDK talks only to an isolated socket. No microphone, daemon
    // launch, account, agent or speech provider is needed.
    #[test]
    fn private_pcm_has_replaceable_previews_one_final_and_no_retries() {
        for mode in ["finish", "cancel", "error", "early_cancel", "early_finish"] {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("speech");
            let listener = UnixListener::bind(&socket).unwrap();
            let peer = thread::spawn(move || {
                let (mut out, _) = listener.accept().unwrap();
                out.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut actions = vec![];
                let mut lengths = vec![];
                let mut id = None;
                for line in BufReader::new(out.try_clone().unwrap()).lines() {
                    let req: Value = serde_json::from_str(&line.unwrap()).unwrap();
                    let mut reply = if req["req"] == "hello" {
                        json!({"ev":"hello_ok","version":1,"server":"test","capabilities":[STREAM,"transcribe_v1"]})
                    } else {
                        assert_eq!(req["req"], "transcribe_stream");
                        assert_eq!(
                            *id.get_or_insert(req["stream_id"].clone()),
                            req["stream_id"]
                        );
                        let op = req["op"].as_str().unwrap();
                        actions.push(op.to_owned());
                        let mut v = json!({"ev":"transcript_stream","stream_id":req["stream_id"],"finished":op=="finish"});
                        if op == "push" {
                            let raw = STANDARD.decode(req["pcm"].as_str().unwrap()).unwrap();
                            assert!(raw.chunks_exact(2).all(|s| s == 8191_i16.to_le_bytes()));
                            lengths.push(raw.len() / 2);
                            if mode == "error" {
                                v = json!({"ev":"error","code":"internal","message":"private provider message"});
                            } else {
                                v["text"] = json!(if lengths.len() == 1 {
                                    "one"
                                } else {
                                    "updated words"
                                });
                            }
                        } else if op == "finish" {
                            v["text"] = json!("final words");
                        }
                        v
                    };
                    reply["v"] = json!(1);
                    reply["reply_to"] = req["id"].clone();
                    writeln!(out, "{reply}").unwrap();
                }
                (actions, lengths)
            });
            let client = JcodeClient::connect(ConnectOptions {
                socket_path: Some(socket),
                ensure_runtime: false,
                ..Default::default()
            })
            .unwrap();
            let audio = Arc::new(Audio::new());
            let mut clock = Clock::new(16_000).unwrap();
            let samples = if mode == "early_finish" { 17 } else { BLOCK };
            audio.capture(&mut clock, &[0.25; BLOCK][..samples], 1);
            let (resume, hold) = mpsc::channel();
            let session = Session::start(
                move || {
                    if mode.starts_with("early_") {
                        hold.recv_timeout(Duration::from_secs(4)).unwrap();
                    }
                    Some(client)
                },
                audio.clone(),
            )
            .unwrap();
            if mode == "early_cancel" {
                drop(session);
                resume.send(()).unwrap();
                let (actions, lengths) = peer.join().unwrap();
                assert!(actions.is_empty() && lengths.is_empty());
                continue;
            }
            if mode == "early_finish" {
                let result = session.finish();
                resume.send(()).unwrap();
                assert_eq!(
                    result
                        .recv_timeout(Duration::from_secs(4))
                        .unwrap()
                        .unwrap(),
                    "final words"
                );
                let (actions, lengths) = peer.join().unwrap();
                assert_eq!(actions, ["start", "push", "finish"]);
                assert_eq!(lengths, [17]);
                continue;
            }
            let wait_preview = |session: &Session| {
                let until = Instant::now() + Duration::from_secs(4);
                loop {
                    session.health().unwrap();
                    if let Some(text) = session.take_partial() {
                        return text;
                    }
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(2));
                }
            };
            if mode != "error" {
                assert_eq!(wait_preview(&session), "one");
            }
            if mode == "finish" {
                audio.capture(&mut clock, &[0.25; BLOCK + 17], 1);
                assert_eq!(wait_preview(&session), "updated words");
                let text = session
                    .finish()
                    .recv_timeout(Duration::from_secs(4))
                    .unwrap()
                    .unwrap();
                assert_eq!(text, "final words");
                let (actions, lengths) = peer.join().unwrap();
                assert_eq!(actions, ["start", "push", "push", "push", "finish"]);
                assert_eq!(lengths, [BLOCK, BLOCK, 17]);
            } else {
                if mode == "error" {
                    let error = session
                        .finish()
                        .recv_timeout(Duration::from_secs(4))
                        .unwrap()
                        .unwrap_err();
                    assert_eq!(error, ERROR);
                } else {
                    drop(session);
                }
                let (actions, lengths) = peer.join().unwrap();
                assert_eq!(actions, ["start", "push", "cancel"]);
                assert_eq!(lengths, [BLOCK]);
            }
        }
    }
}
