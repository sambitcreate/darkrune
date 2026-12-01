//! End-to-end discoverability checks against the real `dr` binary: every parity-wave command
//! and export option must be findable through `dr cli search` and listed by `dr schema commands`.

use std::process::Command;

fn dr_json(args: &[&str]) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_dr"))
        .args(["--format", "json"])
        .args(args)
        .output()
        .expect("run dr");
    assert!(out.status.success(), "dr {args:?} failed: {out:?}");
    serde_json::from_slice(&out.stdout).expect("dr emits JSON")
}

#[test]
fn cli_search_finds_wave_commands_and_export_options() {
    for (term, expected) in [
        ("normalize", "dr normalize"),
        ("psd16", "dr export"),
        ("logo", "dr export"),
        ("contact-sheet", "dr export"),
        ("sharpen-mode", "dr export"),
        ("proof", "dr preview"),
    ] {
        let v = dr_json(&["cli", "search", term]);
        let commands = v["data"]["commands"].as_array().expect("commands array");
        assert!(
            commands
                .iter()
                .any(|c| c["command"].as_str().unwrap_or("").starts_with(expected)),
            "`dr cli search {term}` should list `{expected}`, got {commands:?}"
        );
    }
}

#[test]
fn schema_commands_lists_normalize() {
    let v = dr_json(&["schema", "commands"]);
    let text = v.to_string();
    assert!(text.contains("dr normalize"), "{text}");
    assert!(text.contains("--proof"), "{text}");
    assert!(text.contains("psd16"), "{text}");
}
