use pc_core::store::Root;
use photo_codex::web::templates::Templates;
use serde_json::Value;
use std::path::PathBuf;

#[test]
fn every_template_matches_jinja2_snapshots() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let fixtures = repo.join("rust/tests/fixtures/html");
    let cases: Value =
        serde_json::from_slice(&std::fs::read(fixtures.join("cases.json")).unwrap()).unwrap();
    let templates = Templates::new(&Root::new(&repo));
    let normalize = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    for case in cases["cases"].as_array().unwrap() {
        let mut context = cases["common"].clone();
        context
            .as_object_mut()
            .unwrap()
            .extend(case["context"].as_object().unwrap().clone());
        let name = case["name"].as_str().unwrap();
        let rendered = templates
            .render(case["template"].as_str().unwrap(), &context)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = std::fs::read_to_string(fixtures.join(format!("{name}.html"))).unwrap();
        let (got, want) = (normalize(&rendered), normalize(&want));
        if got != want {
            let first = got
                .chars()
                .zip(want.chars())
                .position(|(a, b)| a != b)
                .unwrap_or(got.len().min(want.len()));
            let section = |s: &str| {
                s.chars()
                    .skip(first.saturating_sub(80))
                    .take(240)
                    .collect::<String>()
            };
            panic!(
                "{name}: HTML differs at {first}\nRust: {}\nPython: {}",
                section(&got),
                section(&want)
            );
        }
    }
}
