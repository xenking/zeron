//! Run the same suite as `zgx test ui` with the engine in our lockfile.
use std::path::Path;
use zgx_script::test_runner;

#[test]
fn luau_suite() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui");
    let report = test_runner::run(&root, None, |outcome| {
        if let Some(reason) = &outcome.failure {
            eprintln!("{} / {}\n{reason}", outcome.file.display(), outcome.name);
        }
    })
    .expect("the ZGX test runner must load the complete UI");
    let count = report.outcomes.len();
    eprintln!("{count} Luau checks");
    assert!(count > 0, "No Luau tests were discovered");
    assert_eq!(report.failed(), 0, "Luau UI failures");
}
