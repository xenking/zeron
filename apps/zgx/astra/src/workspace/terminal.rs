//! Only a live, local workspace can grant the native ZGX view a shell.
//! The clipboard, terminal stream and input never pass through Luau or Jcode.
use super::{Binding, Workspace};
use anyhow::{Context, Result, ensure};
use std::{cell::OnceCell, os::unix::fs::PermissionsExt, path::Path};
use zgx::{
    compose::{component, div},
    reactive::Runtime,
    terminal::{ClipboardRead, Terminal, TerminalOptions},
};

pub(super) struct Shell {
    options: TerminalOptions,
    controller: OnceCell<Terminal>,
}

impl Shell {
    pub(super) fn new(options: TerminalOptions) -> Self {
        Self {
            options,
            controller: OnceCell::new(),
        }
    }

    pub(super) fn controller(&self) -> Option<&Terminal> {
        self.controller.get()
    }

    fn mount(&self, binding: &Binding, rt: &Runtime) -> Result<Terminal> {
        binding.current()?;
        ensure!(binding.local_owner, "Requires a verified local owner");
        if let Some(term) = self.controller() {
            return Ok(term.clone());
        }
        let term = Terminal::new(rt, self.options.clone());
        term.on_clipboard_read(Some(ClipboardRead::deny));
        term.focus();
        let _ = self.controller.set(term.clone());
        Ok(term)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if let Some(term) = self.controller() {
            term.close();
        }
    }
}

impl Workspace {
    pub(crate) fn mount_terminal(&self, rt: &Runtime) -> Option<Terminal> {
        self.terminal
            .as_ref()?
            .mount(self.binding.as_ref()?, rt)
            .ok()
    }

    pub(crate) fn install_terminal(active: impl Fn(&Runtime) -> Option<Terminal> + 'static) {
        let active = std::rc::Rc::new(active);
        zgx_script::host_view("jcode-terminal", move || {
            let active = active.clone();
            component(move |cx| {
                let Some(term) = active(&cx.runtime()) else {
                    return div();
                };
                zgx_terminal::terminal_view(&term)
            })
        });
    }
}

fn login_shell(configured: Option<String>) -> String {
    if let Some(shell) = configured
        && Path::new(&shell).is_absolute()
    {
        return shell;
    }
    // Finder launches can omit SHELL. Use the account's configured shell.
    let mut buf = [0; 16384];
    let mut user = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes the record and strings into the buffers here;
    // copy pw_shell only on success while its backing storage is still live.
    unsafe {
        if libc::getpwuid_r(
            libc::getuid(),
            user.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        ) == 0
            && !result.is_null()
            && !(*result).pw_shell.is_null()
            && let Ok(s) = std::ffi::CStr::from_ptr((*result).pw_shell).to_str()
            && Path::new(s).is_absolute()
        {
            return s.to_owned();
        }
    }
    "/bin/sh".into()
}

pub(super) fn options(root: &super::Checkout) -> Result<TerminalOptions> {
    let configured = if cfg!(test) {
        Some("/bin/sh".into())
    } else {
        std::env::var("SHELL").ok()
    };
    launch(root, login_shell(configured))
}

fn launch(root: &super::Checkout, shell: String) -> Result<TerminalOptions> {
    let dir = root.path.to_str().context("Invalid workspace path")?;
    let meta = Path::new(&shell)
        .metadata()
        .context("Configured shell is unavailable")?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        "Configured shell is not executable"
    );
    // ZGX's Unix PTY treats chdir as best effort. Fail closed if the checkout
    // disappeared and pass paths only as data. Keep app secrets out of the
    // shell environment, including those for the server and the OpenRig bridge.
    let command = r#"cd -P "$ZERON_ROOT" && [ "$PWD" = "$ZERON_ROOT" ] || exit 1
[ "$(/usr/bin/stat -f '%d:%i' .)" = "$ZERON_DIRECTORY_ID" ] || exit 1
exec /usr/bin/env -i HOME="$HOME" USER="$USER" LOGNAME="$LOGNAME" \
    PATH="$PATH" LANG="$LANG" TMPDIR="$TMPDIR" TERM="$TERM" \
    SSH_AUTH_SOCK="$SSH_AUTH_SOCK" COLORTERM="$COLORTERM" SHELL="$ZERON_SHELL" "$ZERON_SHELL" -l"#;
    let mut env = vec![
        ("ZERON_ROOT".into(), dir.into()),
        (
            "ZERON_DIRECTORY_ID".into(),
            format!("{}:{}", root.device, root.inode),
        ),
        ("ZERON_SHELL".into(), shell),
    ];
    #[cfg(test)]
    env.push(("HOME".into(), dir.into()));
    env.push(("BASH_ENV".into(), String::new()));
    Ok(TerminalOptions {
        command: Some(command.into()),
        working_directory: Some(root.path.clone()),
        env,
        ..Default::default()
    })
}

#[test]
fn configured_shell_receives_local_directory_without_interpolating_paths_or_credentials() {
    use std::{fs, process::Command};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("checkout with 'quotes' and $HOME");
    let script = base.join("configured shell; false");
    fs::create_dir(&root).unwrap();
    fs::write(
        &script,
        "#!/bin/sh\nprintf '%s|%s|%s' \"$PWD\" \"$1\" \"${APP_TEST_SECRET-none}\"\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let checkout = super::Checkout::open(root.clone()).unwrap();
    let options = launch(
        &checkout,
        login_shell(Some(script.to_str().unwrap().into())),
    )
    .unwrap();
    let run = || {
        Command::new("/bin/sh")
            .arg("-c")
            .arg(options.command.as_deref().unwrap())
            .current_dir(&base)
            .env_clear()
            .env("APP_TEST_SECRET", "redacted")
            .envs(options.env.clone())
            .output()
            .unwrap()
    };
    let result = run();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        format!("{}|-l|none", root.display())
    );
    fs::rename(&root, base.join("moved")).unwrap();
    let result = run();
    assert!(!result.status.success() && result.stdout.is_empty());
    // The renderer can mount the PTY after another checkout took this name.
    fs::create_dir(&root).unwrap();
    let result = run();
    assert!(!result.status.success() && result.stdout.is_empty());
}
