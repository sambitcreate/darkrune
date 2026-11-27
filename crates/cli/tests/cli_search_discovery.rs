//! End-to-end discoverability checks against the real `rd` binary: every parity-wave command
//! and export option must be findable through `rd cli search` and listed by `rd schema commands`.

use std::process::Command;

fn rd_json(args: &[&str]) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_rd"))
        .args(["--format", "json"])
        .args(args)
        .output()
        .expect("run rd");
    assert!(out.status.success(), "rd {args:?} failed: {out:?}");
    serde_json::from_slice(&out.stdout).expect("rd emits JSON")
}

#[test]
fn cli_search_finds_wave_commands_and_export_options() {
    for (term, expected) in [
        ("normalize", "rd normalize"),
        ("psd16", "rd export"),
        ("logo", "rd export"),
        ("contact-sheet", "rd export"),
        ("sharpen-mode", "rd export"),
        ("proof", "rd preview"),
    ] {
        let v = rd_json(&["cli", "search", term]);
        let commands = v["data"]["commands"].as_array().expect("commands array");
        assert!(
            commands
                .iter()
                .any(|c| c["command"].as_str().unwrap_or("").starts_with(expected)),
            "`rd cli search {term}` should list `{expected}`, got {commands:?}"
        );
    }
}

#[test]
fn schema_commands_lists_normalize() {
    let v = rd_json(&["schema", "commands"]);
    let text = v.to_string();
    assert!(text.contains("rd normalize"), "{text}");
    assert!(text.contains("--proof"), "{text}");
    assert!(text.contains("psd16"), "{text}");
}
