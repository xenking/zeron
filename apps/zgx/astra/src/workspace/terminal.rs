//! Interactive owner PTY. Neither commands nor output pass through an agent.
use std::{
    io::{Read, Write},
    path::Path,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
};

use anyhow::{Result, ensure};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

pub(super) struct Terminal {
    _master: Box<dyn MasterPty + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
    input: SyncSender<Vec<u8>>,
    output: Receiver<Vec<u8>>,
    parser: vt100::Parser,
    pub ended: bool,
}

impl Terminal {
    pub fn start(root: &Path) -> Result<Self> {
        let size = PtySize {
            rows: 28,
            cols: 96,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system().openpty(size)?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut shell = CommandBuilder::new("/bin/zsh");
        shell.args(["-f", "-i"]);
        shell.cwd(root);
        shell.env_clear();
        for key in ["HOME", "USER", "LOGNAME", "LANG", "PATH", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                shell.env(key, value);
            }
        }
        shell.env("TERM", "xterm-256color");
        shell.env("HISTFILE", "/dev/null");
        let child = pair.slave.spawn_command(shell)?;
        drop(pair.slave);
        let (input, lines) = mpsc::sync_channel::<Vec<u8>>(4);
        let (bytes, output) = mpsc::sync_channel(16);
        thread::spawn(move || {
            while let Ok(line) = lines.recv() {
                if writer
                    .write_all(&line)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || bytes.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            _master: pair.master,
            child: Some(child),
            input,
            output,
            parser: vt100::Parser::new(size.rows, size.cols, 0),
            ended: false,
        })
    }

    pub fn poll(&mut self, display: &mut String) -> bool {
        let mut changed = false;
        for _ in 0..16 {
            match self.output.try_recv() {
                Ok(bytes) => {
                    self.parser.process(&bytes);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        if changed {
            *display = self.parser.screen().contents();
        }
        changed
    }

    pub fn line(&self, value: &str) -> Result<()> {
        ensure!(
            value.len() <= 8192 && !value.chars().any(char::is_control),
            "Enter one terminal line at a time"
        );
        self.input.try_send(format!("{value}\r").into_bytes())?;
        Ok(())
    }

    pub fn interrupt(&self) -> Result<()> {
        self.input.try_send(vec![3])?;
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            thread::spawn(move || {
                if matches!(child.try_wait(), Ok(None)) {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            });
        }
    }
}
