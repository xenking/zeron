//! Deterministic records for renderer and reducer tests. Never linked into the app.
use super::*;

fn step(id: &str, title: &str, kind: Kind, turn: &str, start: i64, end: i64) -> Span {
    Span {
        id: id.into(),
        title: title.into(),
        kind,
        parent: (id != turn && kind != Kind::Background).then(|| turn.into()),
        turn: Some(turn.into()),
        row_id: Some(format!("row:{id}")),
        call_id: (kind == Kind::Tool).then(|| format!("call:{id}")),
        actor: Some("Developer".into()),
        host: Some("Test host".into()),
        status: Status::Succeeded,
        start_ms: Some(start * 1000),
        end_ms: Some(end * 1000),
        clock: "server".into(),
        quality: Quality::Server,
        ..Default::default()
    }
}

pub(crate) fn t1() -> Journal {
    use Kind::*;
    let mut j = Journal::new("test/host/session".into(), 1, Coverage::Complete);
    for (id, title, kind, start, end) in [
        ("t1", "Review the desktop integration", Turn, 0, 30),
        ("plan", "Plan", Model, 0, 3),
        ("read", "Read desktop.rs", Tool, 3, 7),
        ("reviewer", "Reviewer", Agent, 3, 14),
        ("nested", "Read session.rs", Tool, 4, 8),
        ("search", "Search draft keys", Tool, 8, 12),
        ("test", "Run regression test", Tool, 7, 15),
        ("edit", "Edit desktop.rs", Tool, 15, 19),
        ("retry", "Re-run regression test", Tool, 19, 28),
        ("report", "Report result", Model, 28, 30),
    ] {
        let mut span = step(id, title, kind, "t1", start, end);
        match id {
            "plan" | "report" | "t1" => {
                let (model, fresh, cached, output, nanos) = match id {
                    "plan" => (Some("Atlas Mini"), 8_400, 12_000, 640, 21_600_000),
                    "report" => (Some("Atlas Pro"), 22_600, 56_000, 1_260, 164_400_000),
                    _ => (None, 31_000, 68_000, 1_900, 186_000_000),
                };
                span.usage = Some(Usage {
                    model: model.map(str::to_owned),
                    provider: model.map(|_| "Sample".to_owned()),
                    input_tokens: Some(fresh),
                    prompt_tokens: Some(fresh + cached),
                    cached_input: Some(cached),
                    output_tokens: Some(output),
                    cost_nanos: Some(nanos),
                    currency: Some("USD".into()),
                    cost_kind: Some(CostKind::Estimate),
                });
            }
            "reviewer" => {
                span.actor = Some("Reviewer".into());
                span.session_id = Some("reviewer-session".into());
            }
            "nested" | "search" => {
                span.parent = Some("reviewer".into());
                span.actor = Some("Reviewer".into());
            }
            "test" | "retry" => {
                let failed = id == "test";
                span.detail.command = Some("justrust test desktop".into());
                span.detail.exit = Some(if failed { 101 } else { 0 });
                span.detail.output = Some(if failed { "1 failed" } else { "1 passed" }.into());
                if failed {
                    span.detail.error = Some("Draft was not restored".into());
                    span.status = Status::Failed;
                }
            }
            "edit" => {
                span.detail.files.push("desktop.rs".into());
                span.turn_diff = true;
            }
            _ => {}
        }
        j.upsert(span);
    }
    j.link(Edge {
        from: "test".into(),
        to: "retry".into(),
        relation: "retry".into(),
        evidence: "fixture:retry:1".into(),
    });
    j
}

pub(crate) fn s1() -> Journal {
    let mut j = t1();
    j.upsert(Span {
        id: "gap".into(),
        kind: Kind::Gap,
        title: "Gap".into(),
        start_ms: Some(30_000),
        end_ms: Some(150_000),
        quality: Quality::Server,
        clock: "server".into(),
        ..Default::default()
    });
    let mut question = step("t2", "Confirm next change", Kind::Turn, "t2", 150, 163);
    question.status = Status::Interrupted;
    j.upsert(question);
    let mut wait = step("ask", "Waiting for answer", Kind::Wait, "t2", 152, 163);
    wait.status = Status::Cancelled;
    j.upsert(wait);
    j.upsert(step(
        "t3",
        "Start background check",
        Kind::Turn,
        "t3",
        164,
        170,
    ));
    j.upsert(step(
        "check",
        "Background check",
        Kind::Background,
        "t3",
        165,
        200,
    ));
    j
}
