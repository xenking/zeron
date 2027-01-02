//! Record state transitions and discrete user gestures. Keep untrusted strings,
//! payloads, host identities and private session keys out of the log API.
use super::*;
use crate::diagnostics::Diagnostics;

type Tag = (&'static str, &'static str);

fn classify(event: &Value) -> Option<Tag> {
    let arg = &event["arg"];
    let action = arg["action"].as_str().unwrap_or_default();
    Some(match event["op"].as_str()? {
        "diagnostics" if action == "panel" => match arg["value"].as_str()? {
            "Hosts" => ("host", "open"),
            "Files" => ("files", "open"),
            "Git" => ("git", "open"),
            "Terminal" => ("terminal", "open"),
            "Queue" => ("queue", "open"),
            "Decision" => ("decision", "open"),
            "Settings" => ("settings", "open"),
            "Results" => ("tool", "open"),
            "Topics" | "Swarm" | "Todos" => ("session", "open"),
            "Cache" | "Context" | "Routing" | "Usage" => ("model", "open"),
            "Skills" | "Tools" | "Mode" => ("ui", "open"),
            "" => ("ui", "close"),
            // Models and OpenRig have their own actions. Never log a raw name.
            _ => return None,
        },
        "connect" => ("host", "connect"),
        "start_jcode" => ("host", "start"),
        "disconnect" => ("host", "disconnect"),
        "reconnect" => ("host", "reconnect"),
        "host" | "default_host" | "forget_host" | "iroh" | "ssh" => ("host", "change"),
        "open" | "new" => ("session", "open"),
        "tab" => ("session", "select"),
        "close" | "close_panes" => ("session", "close"),
        "restore_tabs" | "shared_open" | "shared_open_all" => ("session", "restore"),
        "send" => ("session", "send"),
        "decision" => ("decision", "action"),
        "search_hit" => ("search", "select"),
        "rename" | "collection" | "folders" | "folder" => ("ui", "change"),
        "attach" | "attach_skill" => ("draft", "attach"),
        "remove_file" => ("draft", "detach"),
        "park" | "undo_file" => ("draft", "update"),
        "voice" | "rig_voice" => match action {
            "record" => ("voice", "start"),
            "cancel" | "discard" => ("voice", "cancel"),
            "finish" => ("voice", "stop"),
            "append" | "accept" => ("voice", "accept"),
            "settings" => ("settings", "change"),
            _ => return None,
        },
        "ade" => match action {
            "observed" | "preferences" => return None,
            "access" if arg["value"] == "off" => ("ade", "revoke"),
            "access" => ("ade", "grant"),
            _ => ("ade", "action"),
        },
        "trace" => match action {
            "workflow" | "fleet" | "open_session" | "open_turn" | "turn" | "session" | "result"
            | "turn_diff" => ("trace", "open"),
            "play" | "replay" => ("trace", "play"),
            "close" | "back" | "return_flow" | "return_chat" => ("trace", "close"),
            "select" => ("trace", "select"),
            "refresh" => ("trace", "refresh"),
            _ => return None,
        },
        "rig_place" => match arg["value"].as_str()? {
            "" => ("rig", "close"),
            "Inbox" | "Sent" | "Messages" | "Replies" => ("rig", "inbox"),
            "Files" => ("files", "open"),
            "Press" | "People" | "Agents" => ("rig", "open"),
            _ => return None,
        },
        "rig_mail" => match action {
            "reply" | "answer" | "request" | "ask" => ("rig", "send"),
            "layer" => ("rig", "change"),
            "load" | "messages" => ("rig", "select"),
            _ => return None,
        },
        "rig_press" => ("rig", "select"),
        "rig_files" => match action {
            "save" => ("files", "save"),
            "refresh" | "latest" => ("files", "refresh"),
            "open" | "root" | "roots" | "host" | "pinned" | "link" => ("files", "open"),
            _ => return None,
        },
        "rig" => match action {
            "show" if arg["value"] == "" => ("rig", "close"),
            "show" if arg["value"] == "Fleet" => ("rig", "fleet"),
            "show" if arg["value"] == "Inbox" => ("rig", "inbox"),
            "show" if arg["value"] == "Work" => ("rig", "work"),
            "show" => ("rig", "open"),
            "confirm" => ("rig", "send"),
            "cancel" => ("rig", "cancel"),
            "click" => ("rig", "select"),
            _ => return None,
        },
        "workspace" => match action {
            "git" | "stage" | "unstage" | "staged" | "diff" | "turn_diff" => ("git", "action"),
            "terminal" => ("terminal", "open"),
            "save" => ("files", "save"),
            "open" | "reveal" | "files" => ("files", "open"),
            _ => return None,
        },
        "command" => match arg["kind"].as_str()? {
            "route" | "set_model" | "effort" | "speed" | "persistent_budget" => ("model", "change"),
            "models" | "usage" | "routing" => ("model", "open"),
            "edit" | "remove" | "steer" | "promote" | "reorder" | "hold" | "mode" => {
                ("queue", "change")
            }
            "interrupt" => ("queue", "send"),
            "cancel" => ("session", "cancel"),
            "surface" => ("surface", "action"),
            "earlier" => ("session", "receive"),
            "side" => ("session", "action"),
            _ => return None,
        },
        _ => return None,
    })
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u64::MAX as u128) as u64
}

impl Desktop {
    pub(super) fn logged_action(
        &mut self,
        event: Value,
        image: Option<&zgx::image::ImageData>,
    ) -> Result<(), String> {
        let start = Instant::now();
        let tag = self
            .diagnostics
            .enabled()
            .then(|| classify(&event))
            .flatten();
        if event["op"] == "diagnostics" && event["arg"]["action"] == "panel" {
            if let Some((area, code)) = tag
                && event["token"].as_str() == Some(self.tab().token().as_str())
            {
                self.diagnostics.event(area, code, None, 1);
            }
            return Ok(());
        }
        let result = self.act_with_image(event, image);
        if let Some((area, code)) = tag {
            let code = if result.is_ok() { code } else { "denied" };
            self.diagnostics.event(area, code, Some(elapsed(start)), 1);
        } else if result.is_err() {
            self.diagnostics.event("ui", "failed", None, 1);
        }
        result
    }

    pub(super) fn diagnostic_action(&mut self, arg: &Value) -> Result<(), String> {
        self.dirty = true;
        let sent = match arg["action"].as_str() {
            Some("enabled") => self.diagnostics.set_enabled(
                arg["value"]
                    .as_bool()
                    .ok_or("Choose a recording setting.")?,
            ),
            Some("clear") => self.diagnostics.clear(),
            Some("show") => {
                let path = self
                    .diagnostics
                    .directory()
                    .ok_or("Local diagnostics are unavailable.")?;
                std::process::Command::new("/usr/bin/open")
                    .arg(path)
                    .status()
                    .is_ok_and(|s| s.success())
            }
            _ => false,
        };
        self.diagnostics_pending = self.diagnostics.busy();
        if !sent {
            return Err("Cannot update local diagnostics.".into());
        }
        if matches!(arg["action"].as_str(), Some("enabled" | "clear")) {
            // Never infer transitions or durations across a recording boundary.
            for tab in &mut self.tabs {
                tab.activity = tab.snapshot_activity(&self.rig);
            }
        }
        Ok(())
    }
}

// One small snapshot per tab. No allocations or timers for individual tokens.
#[derive(Default)]
pub(super) struct Activity {
    online: bool,
    attached: bool,
    running: bool,
    transcribing: bool,
    queue: usize,
    asks: usize,
    surfaces: usize,
    error: bool,
    file_error: bool,
    route_blocked: bool,
    account_error: bool,
    incomplete: bool,
    read_only: bool,
    uncertain: bool,
    turn_start: Option<Instant>,
    pending: Option<Instant>,
}

impl Activity {
    pub(super) fn connecting(&mut self) {
        self.pending = Some(Instant::now());
    }
}

impl Tab {
    fn snapshot_activity(&self, rig: &Rig) -> Activity {
        let v = &self.harness.view;
        Activity {
            online: v.online,
            attached: v.session_id.is_some(),
            read_only: v.session_id.is_some() && v.read_only,
            running: v.running,
            transcribing: v.transcribing,
            queue: v.queue.len(),
            asks: v.decisions.len(),
            surfaces: v.surfaces.len(),
            error: v.error.is_some(),
            file_error: !self.workspace.view.error.is_empty(),
            route_blocked: v.route_blocked,
            account_error: v.account_usage_error.is_some(),
            incomplete: v.host_id.as_deref().is_some_and(|id| rig.incomplete(id)),
            uncertain: v.unconfirmed_id.is_some(),
            ..Activity::default()
        }
    }

    pub(super) fn observe(&mut self, log: &Diagnostics, rig: &Rig) {
        if !log.enabled() {
            return;
        }
        let current = self.snapshot_activity(rig);
        let prev = std::mem::replace(&mut self.activity, current);
        let now = &mut self.activity;
        now.turn_start = prev.turn_start;
        now.pending = prev.pending;
        let v = &self.harness.view;
        let route = match &self.host.profile {
            Profile::Iroh { .. } => "iroh",
            Profile::Ssh { .. } => "ssh",
            Profile::Paired { .. } => "paired",
            Profile::Private { .. } => "rig",
            _ => "local",
        };
        if v.status == "Connecting" && now.pending.is_none() {
            now.pending = Some(Instant::now());
        }
        if now.online != prev.online {
            log.event(
                route,
                if now.online { "connected" } else { "offline" },
                now.pending.take().map(elapsed),
                1,
            );
        }
        if now.attached != prev.attached || now.read_only != prev.read_only {
            log.event(
                "session",
                if !now.attached {
                    "detach"
                } else if now.read_only {
                    "read_only"
                } else {
                    "attach"
                },
                None,
                1,
            );
        }
        if now.running != prev.running {
            if now.running {
                now.turn_start = Some(Instant::now());
                log.event("session", "start", None, 1);
            } else {
                log.event("session", "stop", now.turn_start.take().map(elapsed), 1);
            }
        }
        if now.transcribing != prev.transcribing {
            log.event(
                "voice",
                if now.transcribing {
                    "transcribe"
                } else if v.transcript.is_some() {
                    "ready"
                } else {
                    "stop"
                },
                None,
                1,
            );
        }
        for (area, n, last) in [
            ("queue", now.queue, prev.queue),
            ("decision", now.asks, prev.asks),
            ("surface", now.surfaces, prev.surfaces),
        ] {
            if last != n {
                log.event(area, "update", None, 1);
            }
        }
        if now.error && !prev.error {
            log.event(route, "error", now.pending.take().map(elapsed), 1);
        }
        if v.status == "Offline" {
            now.pending = None;
        }
        for (flag, was, area, code) in [
            (now.route_blocked, prev.route_blocked, "model", "blocked"),
            (now.account_error, prev.account_error, "model", "error"),
            (now.incomplete, prev.incomplete, "rig", "unavailable"),
            (now.uncertain, prev.uncertain, "session", "unconfirmed"),
            (now.file_error, prev.file_error, "files", "error"),
        ] {
            if flag && !was {
                log.event(area, code, None, 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resuming_diagnostics_does_not_report_activity_during_the_pause() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("profile");
        let mut app = Desktop::new(Store::open(path.clone()).unwrap()).unwrap();
        app.diagnostics = Diagnostics::new(path.clone());
        let tab = &mut app.tabs[app.active];
        tab.harness.view.running = true;
        tab.observe(&app.diagnostics, &app.rig);
        let toggle = |app: &mut Desktop, value| {
            app.diagnostic_action(&json!({"action":"enabled", "value":value}))
                .unwrap();
            let start = Instant::now();
            while app.diagnostics.busy() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(app.diagnostics.enabled(), value);
        };
        toggle(&mut app, false);
        let tab = &mut app.tabs[app.active];
        tab.harness.view.running = false;
        tab.harness.view.error = Some("silent".into());
        tab.activity.connecting();
        toggle(&mut app, true);
        let tab = &mut app.tabs[app.active];
        tab.observe(&app.diagnostics, &app.rig);
        assert!(tab.activity.turn_start.is_none() && tab.activity.pending.is_none());
        tab.harness.view.online = true;
        tab.observe(&app.diagnostics, &app.rig);
        drop(app);
        let records = std::fs::read_to_string(path.join("diagnostics/events.jsonl")).unwrap();
        let codes: Vec<_> = records
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["code"].clone())
            .collect();
        assert_eq!(codes, ["start", "connected"]);
    }

    #[test]
    fn manual_disconnect_is_observed_before_the_next_connection() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("profile");
        let mut app = Desktop::new(Store::open(path.clone()).unwrap()).unwrap();
        app.diagnostics = Diagnostics::new(path.clone());
        let tab = &mut app.tabs[app.active];
        tab.harness.view.online = true;
        tab.observe(&app.diagnostics, &app.rig);
        app.act(json!({"op":"disconnect", "token":app.tab().token()}))
            .unwrap();
        assert!(!app.tab().activity.online);
        let tab = &mut app.tabs[app.active];
        tab.harness.view.online = true;
        tab.observe(&app.diagnostics, &app.rig);
        drop(app);
        let records = std::fs::read_to_string(path.join("diagnostics/events.jsonl")).unwrap();
        assert_eq!(records.matches("\"connected\"").count(), 2);
        assert_eq!(records.matches("\"offline\"").count(), 1);
    }

    #[test]
    fn message_connection_failures_and_draft_input_never_record_private_values() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("profile");
        let mut app = Desktop::new(Store::open(path.clone()).unwrap()).unwrap();
        app.diagnostics = Diagnostics::new(path.clone());
        let token = app.tab().token();
        app.act(
            json!({"op":"diagnostics","token":"stale","arg":{"action":"panel","value":"Hosts"}}),
        )
        .unwrap();
        let private = "private-draft /tmp/private-file example@host.test";
        for _ in 0..20 {
            app.act(json!({"op":"draft","token":token,"arg":{"text":private}}))
                .unwrap();
        }
        assert!(
            app.act(json!({"op":"workspace","token":token,"arg":{"action":"save","path":private}}))
                .is_err()
        );
        let tab = &mut app.tabs[app.active];
        tab.harness.view.error = Some(private.to_owned());
        tab.harness.view.unconfirmed_id = Some(private.to_owned());
        tab.harness.view.account_usage_error = Some(private.to_owned());
        tab.harness.view.transcript = Some(private.to_owned());
        for _ in 0..1000 {
            tab.observe(&app.diagnostics, &app.rig);
        }
        drop(app);
        let records = std::fs::read_to_string(path.join("diagnostics/events.jsonl")).unwrap();
        for needle in ["private", "example@", "/tmp/", "draft"] {
            assert!(!records.contains(needle));
        }
        for needle in ["unconfirmed", "denied", "error", "model"] {
            assert!(records.contains(needle));
        }
        assert_eq!(records.lines().count(), 4);
    }
    #[test]
    fn classify_only_discrete_gestures_never_values_or_keystrokes() {
        for action in ["request", "ask", "reply", "answer"] {
            assert_eq!(
                classify(&json!({"op":"rig_mail","arg":{"action":action,"text":"private"}})),
                Some(("rig", "send"))
            );
        }
        assert_eq!(
            classify(&json!({"op":"rig_files","arg":{"action":"save","content":"private"}})),
            Some(("files", "save"))
        );
        assert!(
            classify(&json!({"op":"rig_mail","arg":{"action":"typing","text":"private"}}))
                .is_none()
        );
        for (kind, tag) in [
            ("cancel", ("session", "cancel")),
            ("interrupt", ("queue", "send")),
            ("reorder", ("queue", "change")),
            ("hold", ("queue", "change")),
            ("mode", ("queue", "change")),
        ] {
            assert_eq!(
                classify(&json!({"op":"command", "arg":{"kind":kind}})),
                Some(tag)
            );
        }
        for op in [
            "draft",
            "search",
            "panes",
            "diagnostics",
            "secret-operation",
        ] {
            assert!(classify(&json!({"op":op,"arg":{"text":"private draft"}})).is_none());
        }
        assert!(
            classify(&json!({"op":"diagnostics","arg":{"action":"panel","value":"private-path"}}))
                .is_none()
        );
        for (section, code) in [("Fleet", "fleet"), ("Inbox", "inbox"), ("Work", "work")] {
            assert_eq!(
                classify(&json!({"op":"rig","arg":{"action":"show","value":section}})),
                Some(("rig", code))
            );
        }
        for (op, action) in [
            ("trace", "query"),
            ("workspace", "input"),
            ("ade", "observed"),
            ("ade", "preferences"),
        ] {
            assert!(classify(&json!({"op":op,"arg":{"action":action}})).is_none());
        }
        assert_eq!(
            classify(
                &json!({"op":"workspace","arg":{"action":"save","path":"private-path","value":"private"}})
            ),
            Some(("files", "save"))
        );
        assert_eq!(
            classify(&json!({"op":"command","arg":{"kind":"set_model","account":"private"}})),
            Some(("model", "change"))
        );
    }
}
