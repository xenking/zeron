// Exercise the SDK on the same private Unix peer as the other draft tests.
use super::*;

const MODEL: &str = "gpt-6.3-astra";

#[derive(Clone, Copy, PartialEq)]
enum Peer {
    OAuth,
    Legacy,
    NoCommands,
    Key,
    Mixed,
    WrongAck,
    InvalidAck,
    StaleRead,
}

fn host(peer: Peer, run: impl FnOnce(&mut Worker)) -> Vec<Value> {
    let mut caps = vec![
        "sessions",
        "runtime_info",
        "draft_model_catalog",
        "queued_model_switch_v1",
    ];
    if peer != Peer::Legacy {
        caps.push("persistent_budget_v1");
    }
    if peer != Peer::NoCommands {
        caps.push("runtime_commands");
    }
    let oauth = json!({"model":MODEL,"provider":"OpenAI","api_method":"openai-oauth",
        "account":"openai:team","available":true,"detail":"Subscription",
        "reasoning_efforts":["high","persistent"],"speed_options":[
            {"mode":"standard","availability":"available"},
            {"mode":"ultrafast","availability":"available"}]});
    let mut key = oauth.clone();
    key["api_method"] = json!("openai-api-key");
    key["account"] = json!("openai:key");
    let routes = match peer {
        Peer::Key => vec![key],
        Peer::Mixed => vec![oauth, key],
        _ => vec![oauth],
    };
    let mut effort = json!("high");
    let mut speed = json!("standard");
    let mut minutes = 1440u16;
    exercise_with(
        move |q| {
            Some(match q["req"].as_str()? {
                "hello" => json!({"ev":"hello_ok","version":1,"server":"test","capabilities":caps}),
                "list_draft_models" => json!({"ev":"draft_models","current":MODEL,"routes":routes}),
                "set_model" => {
                    json!({"ev":"model_switch","session_id":"root","model":MODEL,"state":"applied"})
                }
                "set_reasoning_effort" => {
                    effort = q["effort"].clone();
                    json!({"ev":"ok"})
                }
                "set_speed_mode" => {
                    speed = q["speed_mode"].clone();
                    json!({"ev":"speed_mode_changed","session_id":"root","speed_mode":speed,
                        "speed_options":routes[0]["speed_options"]})
                }
                "get_runtime_info" => json!({"ev":"runtime_info","session_id":"root","model":MODEL,
                    "provider":"OpenAI","auth_method":"oauth","account_label":"team",
                    "reasoning_effort":effort,"speed_mode":speed,
                    "speed_options":routes[0]["speed_options"],"routes":routes}),
                "runtime_command" => {
                    assert_eq!(q["command"], "persistent_budget");
                    assert_eq!(q["session_id"], "root");
                    if let Some(args) = q.get("args") {
                        let value: u16 = args[0].as_str().unwrap().parse().unwrap();
                        assert_eq!(args, &json!([value.to_string()]));
                        if peer != Peer::WrongAck {
                            minutes = value;
                        }
                        if peer == Peer::InvalidAck {
                            return Some(
                                json!({"ev":"runtime_command_result","command":q["command"],
                                "session_id":"root","message":"Budget","data":{}}),
                            );
                        }
                    } else if peer == Peer::StaleRead {
                        minutes = 1440;
                    }
                    json!({"ev":"runtime_command_result","command":q["command"],
                        "session_id":"root","message":"Budget","data":{"supported":true,
                        "minutes":minutes,"default_minutes":1440,"min_minutes":1,"max_minutes":1440}})
                }
                _ => return None,
            })
        },
        run,
    )
}

fn draft(w: &mut Worker) {
    w.view.session_id = None;
    w.command(Command::Models).unwrap();
    w.command(Command::SetModel {
        model: MODEL.into(),
    })
    .unwrap();
    w.command(Command::Effort {
        effort: "persistent".into(),
    })
    .unwrap();
}

fn select(w: &mut Worker, minutes: u16) {
    draft(w);
    let budget = w.view.persistent_budget.unwrap();
    assert!(budget.supported);
    assert_eq!(budget.default_minutes, 1440);
    assert_eq!(
        (budget.minutes, budget.min_minutes, budget.max_minutes),
        (1440, 1, 1440)
    );
    w.command(Command::PersistentBudget { minutes }).unwrap();
    w.command(Command::Speed {
        mode: api::SpeedMode::Ultrafast,
    })
    .unwrap();
    assert_eq!(w.view.draft_route().persistent_minutes, Some(minutes));
}

fn assert_sent(trace: &[Value], minutes: u16) {
    let expected = [
        "set_model",
        "set_reasoning_effort",
        "runtime_command",
        "set_speed_mode",
        "get_runtime_info",
        "runtime_command",
        "send_message",
    ];
    let sent: Vec<_> = trace
        .iter()
        .filter(|q| expected.contains(&q["req"].as_str().unwrap()))
        .collect();
    let ops: Vec<_> = sent.iter().map(|q| q["req"].as_str().unwrap()).collect();
    assert_eq!(ops, expected);
    assert_eq!(sent[0]["model"], MODEL);
    assert_eq!(sent[1]["effort"], "persistent");
    assert_eq!(sent[2]["args"], json!([minutes.to_string()]));
    assert_eq!(sent[3]["speed_mode"], "ultrafast");
    assert!(sent[5].get("args").is_none());
    assert_eq!(sent[6]["content"], "First A");
}

#[test]
fn persistent_minutes_survive_restore_and_do_not_cross_tabs() {
    let first = host(Peer::OAuth, |a| {
        select(a, 90);
        let tmp = tempfile::tempdir().unwrap();
        let store = crate::profile::Store::open(tmp.path().join("profiles")).unwrap();
        let mut saved = store.load("draft:a").unwrap();
        saved.route = a.view.draft_route();
        store.save("draft:a", &mut saved).unwrap();
        let second = host(Peer::OAuth, |b| {
            select(b, 30);
            let mut other = store.load("draft:b").unwrap();
            other.route = b.view.draft_route();
            store.save("draft:b", &mut other).unwrap();
            assert_eq!(a.view.draft_route(), saved.route);
            b.command(first_prompt()).unwrap();
            assert_eq!(b.view.persistent_budget.unwrap().minutes, 30);
        });
        assert_sent(&second, 30);
        assert_eq!(
            store.load("draft:b").unwrap().route.persistent_minutes,
            Some(30)
        );
        a.command(Command::CancelModel).unwrap();
        assert_eq!(a.view.draft_route(), DraftRoute::default());
        a.view
            .restore_route(store.load("draft:a").unwrap().route, None);
        a.command(Command::Models).unwrap();
        assert_eq!(a.view.persistent_budget.unwrap().minutes, 90);
        a.command(first_prompt()).unwrap();
        assert_eq!(a.view.draft_route(), DraftRoute::default());
    });
    assert_sent(&first, 90);
}

#[test]
fn unconfirmed_persistent_budget_holds_first_prompt_and_retry() {
    for peer in [Peer::WrongAck, Peer::StaleRead] {
        let trace = host(peer, |w| {
            select(w, 90);
            assert!(w.command(first_prompt()).is_err());
            assert!(w.view.route_blocked);
            assert!(
                w.command(Command::Send {
                    text: "Retry".into()
                })
                .is_err()
            );
        });
        assert!(
            trace
                .iter()
                .any(|q| q["req"] == "runtime_command" && q["args"] == json!(["90"]))
        );
        assert_eq!(
            trace
                .iter()
                .any(|q| q["req"] == "runtime_command" && q.get("args").is_none()),
            peer == Peer::StaleRead
        );
        assert!(trace.iter().all(|q| q["req"] != "send_message"));
    }
}

#[test]
fn malformed_persistent_confirmation_holds_an_attached_prompt() {
    let trace = host(Peer::InvalidAck, |w| {
        w.runtime_info().unwrap();
        w.command(Command::Effort {
            effort: "persistent".into(),
        })
        .unwrap();
        assert_eq!(w.view.persistent_budget.unwrap().minutes, 1440);
        assert!(!w.view.route_blocked);
        assert!(
            w.command(Command::PersistentBudget { minutes: 15 })
                .is_err()
        );
        assert!(w.view.route_blocked && w.view.persistent_budget.is_none());
        assert!(w.command(first_prompt()).is_err());
    });
    assert!(trace.iter().all(|q| q["req"] != "send_message"));
}

#[test]
fn persistent_budget_requires_both_capabilities_and_unambiguous_oauth() {
    for peer in [Peer::Legacy, Peer::NoCommands, Peer::Key, Peer::Mixed] {
        let trace = host(peer, |w| {
            draft(w);
            assert!(!w.view.persistent_budget.is_some_and(|b| b.supported));
            assert!(
                w.command(Command::PersistentBudget { minutes: 90 })
                    .is_err()
            );
            assert!(w.view.draft_route().persistent_minutes.is_none());
            // A newer saved draft must not fall back to the host's default.
            let mut saved = w.view.draft_route();
            saved.persistent_minutes = Some(90);
            saved.blocked = false;
            w.view.restore_route(saved, None);
            assert!(w.command(first_prompt()).is_err());
            assert!(w.view.session_id.is_none());
            assert_eq!(w.view.draft_route().persistent_minutes, Some(90));
            if peer == Peer::Legacy {
                let old: DraftRoute =
                    serde_json::from_value(json!({"model":MODEL,"effort":"high"})).unwrap();
                assert!(old.persistent_minutes.is_none());
                w.view.restore_route(old, None);
                w.command(first_prompt()).unwrap();
            }
        });
        assert!(trace.iter().all(|q| q["req"] != "runtime_command"));
        assert_eq!(
            trace.iter().any(|q| q["req"] == "send_message"),
            peer == Peer::Legacy
        );
    }
}
