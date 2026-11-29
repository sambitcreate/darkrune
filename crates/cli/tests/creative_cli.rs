//! Hermetic integration tests for `rd creative`, `rd fx`, `rd look`, and `rd batch run`
//! (`EditOp::ApplyLook` / `EditOp::RemixLook`), running in isolated temp dirs via `XDG_CONFIG_HOME`
//! so the user's real `~/.config/rune-darkroom` is never touched.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use rune_editor_core::PhotoMeta;
use serde_json::{Value, json};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "rune-cli-creative-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_tiny_png(path: &Path) {
    // Valid 4x4 8-bit RGB PNG generated with miniz_oxide-free standard image crate or minimal valid PNG bytes.
    // Using image crate via rune_editor_decode? No extra dev-dep needed: construct a valid 2x2 grayscale PNG!
    // IHDR: 2x2, bit depth 8, color type 0 (grayscale)
    let mut png: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in tag.iter().chain(data.iter()) {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    let ihdr = [
        0, 0, 0, 2, // width = 2
        0, 0, 0, 2, // height = 2
        8, // bit depth = 8
        0, // color type = grayscale
        0, 0, 0, // compression, filter, interlace
    ];
    push_chunk(&mut png, b"IHDR", &ihdr);
    // Raw scanlines (uncompressed deflate block inside zlib):
    // Row 0: filter=0, px=60, 140
    // Row 1: filter=0, px=90, 210
    let raw = [0u8, 60, 140, 0u8, 90, 210];
    let mut zlib = vec![0x78, 0x01]; // zlib header (no compression)
    zlib.push(0x01); // final stored block
    let len = raw.len() as u16;
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    // Adler-32 checksum of raw
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    let adler = (s2 << 16) | s1;
    zlib.extend_from_slice(&adler.to_be_bytes());
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).expect("write tiny png");
}

fn rd_cmd(xdg: &Path, args: &[&str]) -> (bool, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_rd"))
        .env("XDG_CONFIG_HOME", xdg)
        .args(["--format", "json"])
        .args(args)
        .output()
        .expect("run rd");
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "rd {args:?} invalid JSON ({e}): stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.success(), parsed)
}

#[test]
fn cli_creative_kb_and_textures_hermetic() {
    let tmp = unique_temp_dir("kb");
    let xdg = tmp.join("xdg");
    let photo = tmp.join("sample.png");
    let custom_tex = tmp.join("custom_grain.png");
    write_tiny_png(&photo);
    write_tiny_png(&custom_tex);

    let (ok, list) = rd_cmd(&xdg, &["creative", "kb", "list", "--category", "film"]);
    assert!(ok, "{list}");
    assert_eq!(list["data"]["film_stocks"].as_array().unwrap().len(), 20);

    let (ok, search) = rd_cmd(
        &xdg,
        &[
            "creative",
            "kb",
            "search",
            "halation",
            "--category",
            "process",
        ],
    );
    assert!(ok, "{search}");
    assert!(
        !search["data"]["analog_processes"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let (ok, show) = rd_cmd(
        &xdg,
        &["creative", "kb", "show", "special_eight_fill_vs_opacity"],
    );
    assert!(ok, "{show}");
    assert_eq!(show["data"]["category"], "recipe_rule");

    let (ok, suggest) = rd_cmd(
        &xdg,
        &["creative", "kb", "suggest", photo.to_str().unwrap()],
    );
    assert!(ok, "{suggest}");
    assert!(
        !suggest["data"]["suggestions"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let (ok, tex_list) = rd_cmd(
        &xdg,
        &["creative", "textures", "list", "--category", "paper"],
    );
    assert!(ok, "{tex_list}");
    assert_eq!(tex_list["data"]["count"], 4);

    let (ok, tex_show) = rd_cmd(&xdg, &["creative", "textures", "show", "paper_cotton_rag"]);
    assert!(ok, "{tex_show}");
    assert_eq!(tex_show["data"]["tile_stats"]["width"], 512);

    // Import custom PNG texture hermetically into XDG_CONFIG_HOME
    let (ok, tex_imp) = rd_cmd(
        &xdg,
        &[
            "creative",
            "textures",
            "import",
            custom_tex.to_str().unwrap(),
            "--name",
            "studio_linen",
        ],
    );
    assert!(ok, "{tex_imp}");
    assert_eq!(tex_imp["data"]["id"], "user:studio_linen");
    assert!(
        xdg.join("rune-darkroom/textures/studio_linen.png")
            .is_file()
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn cli_fx_stack_lifecycle_and_dry_run() {
    let tmp = unique_temp_dir("fx");
    let xdg = tmp.join("xdg");
    let photo = tmp.join("shot.png");
    write_tiny_png(&photo);
    let p = photo.to_str().unwrap();

    // Dry-run add must not create a sidecar
    let (ok, dry) = rd_cmd(&xdg, &["--dry-run", "fx", "add", p, "--type", "halation"]);
    assert!(ok, "{dry}");
    assert_eq!(dry["dry_run"], true);
    assert!(PhotoMeta::load_sidecar(&photo).unwrap().is_none());

    // Real add: halation + texture_stack with blend-if and Special-8 fill
    let (ok, a1) = rd_cmd(
        &xdg,
        &[
            "fx",
            "add",
            p,
            "--type",
            "halation",
            "--name",
            "Backing Glow",
            "--param",
            "amount=0.8",
            "--param",
            "threshold=1.1",
        ],
    );
    assert!(ok, "{a1}");
    assert_eq!(a1["data"]["layer_count"], 1);

    let (ok, a2) = rd_cmd(
        &xdg,
        &[
            "fx",
            "add",
            p,
            "--type",
            "texture_stack",
            "--texture",
            "paper_cotton_rag",
            "--blend",
            "color_burn",
            "--opacity",
            "0.75",
            "--fill",
            "0.35",
            "--blend-if",
            "0.0,0.28,0.85,1.0",
            "--seed",
            "123",
            "--param",
            "mode=paper_burn",
        ],
    );
    assert!(ok, "{a2}");
    assert_eq!(a2["data"]["layer_count"], 2);

    // Update, reorder, mask-add, reroll, list, remove, clear
    let (ok, upd) = rd_cmd(
        &xdg,
        &[
            "fx",
            "update",
            p,
            "--index",
            "1",
            "--enabled",
            "false",
            "--fill",
            "0.45",
        ],
    );
    assert!(ok, "{upd}");
    assert_eq!(upd["data"]["layer"]["enabled"], false);

    let (ok, reord) = rd_cmd(&xdg, &["fx", "reorder", p, "--from", "1", "--to", "0"]);
    assert!(ok, "{reord}");
    assert_eq!(reord["data"]["layers"][0]["type"], "texture_stack");

    let (ok, mask) = rd_cmd(
        &xdg,
        &[
            "fx", "mask-add", p, "--index", "0", "--kind", "radial", "--op", "subtract",
        ],
    );
    assert!(ok, "{mask}");
    assert_eq!(mask["data"]["mask_count"], 1);

    let (ok, reroll) = rd_cmd(&xdg, &["fx", "reroll", p, "--seed", "999"]);
    assert!(ok, "{reroll}");
    assert_eq!(reroll["data"]["look_seed"], 999);

    let (ok, list) = rd_cmd(&xdg, &["fx", "list", p]);
    assert!(ok, "{list}");
    assert_eq!(list["data"]["layer_count"], 2);

    let (ok, rem) = rd_cmd(&xdg, &["fx", "remove", p, "--index", "0"]);
    assert!(ok, "{rem}");
    assert_eq!(rem["data"]["layer_count"], 1);

    let (ok, clr) = rd_cmd(&xdg, &["fx", "clear", p]);
    assert!(ok, "{clr}");
    assert_eq!(clr["data"]["cleared_count"], 1);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn cli_look_save_apply_remix_export_import_and_batch() {
    let tmp = unique_temp_dir("look");
    let xdg = tmp.join("xdg");
    let p1 = tmp.join("frame_01.png");
    let p2 = tmp.join("frame_02.png");
    write_tiny_png(&p1);
    write_tiny_png(&p2);
    let s1 = p1.to_str().unwrap();
    let s2 = p2.to_str().unwrap();

    // List built-in looks
    let (ok, list) = rd_cmd(&xdg, &["look", "list"]);
    assert!(ok, "{list}");
    assert_eq!(list["data"]["count"], 14);

    // Apply built-in look across 2 photos with deterministic per-photo seeding
    let (ok, app) = rd_cmd(
        &xdg,
        &[
            "look",
            "apply",
            "portra_400_cotton",
            s1,
            s2,
            "--intensity",
            "0.85",
            "--per-photo-seed",
        ],
    );
    assert!(ok, "{app}");
    let items = app["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_ne!(
        items[0]["look_seed"], items[1]["look_seed"],
        "per-photo seeds must differ deterministically across frames"
    );

    // Save photo 1 as a custom repeatable .rlook.json Look
    let (ok, saved) = rd_cmd(
        &xdg,
        &[
            "look",
            "save",
            s1,
            "--name",
            "Editorial Cotton Test",
            "--description",
            "Hermetic test look",
            "--tags",
            "editorial,test",
            "--mood",
            "warm",
            "--seed-policy",
            "per-photo",
        ],
    );
    assert!(ok, "{saved}");
    assert_eq!(saved["data"]["id"], "editorial_cotton_test");

    // Export to .rlook.json (refuse non-.rlook.json)
    let bad_out = tmp.join("nope.json");
    let (ok_bad, _) = rd_cmd(
        &xdg,
        &[
            "look",
            "export",
            "editorial_cotton_test",
            "-o",
            bad_out.to_str().unwrap(),
        ],
    );
    assert!(!ok_bad, "export must require .rlook.json extension");

    let good_out = tmp.join("shared.rlook.json");
    let (ok, exp) = rd_cmd(
        &xdg,
        &[
            "look",
            "export",
            "editorial_cotton_test",
            "-o",
            good_out.to_str().unwrap(),
        ],
    );
    assert!(ok, "{exp}");
    assert!(good_out.is_file());

    // Import under a new name
    let (ok, imp) = rd_cmd(
        &xdg,
        &[
            "look",
            "import",
            good_out.to_str().unwrap(),
            "--name",
            "Reimported Look",
        ],
    );
    assert!(ok, "{imp}");
    assert_eq!(imp["data"]["id"], "reimported_look");

    // Remix & Randomize
    let (ok, remix) = rd_cmd(
        &xdg,
        &[
            "look",
            "remix",
            "portra_400_cotton",
            "cinestill_800t_halation",
            s2,
            "--weight",
            "0.4",
            "--save-as",
            "Warm Neon",
        ],
    );
    assert!(ok, "{remix}");
    assert!(
        xdg.join("rune-darkroom/looks/warm_neon.rlook.json")
            .is_file()
    );

    let (ok, rand) = rd_cmd(
        &xdg,
        &["look", "randomize", s2, "--scope", "subtle", "--seed", "77"],
    );
    assert!(ok, "{rand}");

    // Delete user look
    let (ok, del) = rd_cmd(&xdg, &["look", "delete", "reimported_look"]);
    assert!(ok, "{del}");

    // Declarative `rd batch run` using EditOp::ApplyLook and EditOp::RemixLook
    let batch_dir = tmp.join("batch");
    std::fs::create_dir_all(&batch_dir).unwrap();
    let bp1 = batch_dir.join("b1.png");
    let bp2 = batch_dir.join("b2.png");
    write_tiny_png(&bp1);
    write_tiny_png(&bp2);
    let job_path = tmp.join("job.json");
    let job = json!({
        "schema_version": 1,
        "agent": "test-batch",
        "inputs": { "paths": [bp1, bp2] },
        "pipeline": [
            {
                "name": "Apply + Remix",
                "ops": [
                    { "op": "apply_look", "id": "portra_400_cotton", "intensity": 0.9 },
                    { "op": "remix_look", "look_a": "portra_400_cotton", "look_b": "ilford_hp5_baryta", "mix": 0.3, "intensity": 0.85 }
                ]
            }
        ],
        "sidecar_mode": "update",
        "exports": []
    });
    std::fs::write(&job_path, serde_json::to_string_pretty(&job).unwrap()).unwrap();

    let batch_out = Command::new(env!("CARGO_BIN_EXE_rd"))
        .env("XDG_CONFIG_HOME", &xdg)
        .args([
            "--format",
            "json",
            "batch",
            "run",
            job_path.to_str().unwrap(),
        ])
        .output()
        .expect("run rd batch");
    assert!(
        batch_out.status.success(),
        "batch failed: {}",
        String::from_utf8_lossy(&batch_out.stdout)
    );
    let m1 = PhotoMeta::load_sidecar(&bp1).unwrap().expect("b1 sidecar");
    let m2 = PhotoMeta::load_sidecar(&bp2).unwrap().expect("b2 sidecar");
    assert!(!m1.recipe.creative_layers.is_empty());
    assert_ne!(
        m1.recipe.look_seed, m2.recipe.look_seed,
        "batch remix_look must assign distinct deterministic per-photo seeds"
    );

    // Discovery checks: rd cli search, rd capabilities, rd schema commands
    let (ok, cap) = rd_cmd(&xdg, &["capabilities"]);
    assert!(ok, "{cap}");
    assert_eq!(cap["data"]["builtin_looks"].as_array().unwrap().len(), 14);

    let (ok, srch) = rd_cmd(&xdg, &["cli", "search", "rlook"]);
    assert!(ok, "{srch}");
    assert!(!srch["data"]["commands"].as_array().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn cli_p1_p2_look_macro_canonical_seed_dry_run_and_blend_if() {
    let tmp = unique_temp_dir("p1p2");
    let xdg = tmp.join("xdg");
    let dir_a = tmp.join("dir_a");
    let dir_b = tmp.join("dir_b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let photo_a = dir_a.join("IMG_0042.png");
    let photo_b = dir_b.join("IMG_0042.png");
    let custom_tex = tmp.join("paper_custom.png");
    write_tiny_png(&photo_a);
    write_tiny_png(&photo_b);
    write_tiny_png(&custom_tex);

    // 1. `rd fx schema` returns 14 kinds and 17 blend modes (incl. Special-8 vivid_light/linear_light/hard_mix)
    let (ok, schema) = rd_cmd(&xdg, &["fx", "schema"]);
    assert!(ok, "{schema}");
    assert_eq!(schema["data"]["kinds"].as_array().unwrap().len(), 14);
    let blend_slugs: Vec<&str> = schema["data"]["blend_modes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["slug"].as_str())
        .collect();
    assert_eq!(blend_slugs.len(), 17);
    assert!(blend_slugs.contains(&"vivid_light"));
    assert!(blend_slugs.contains(&"linear_light"));
    assert!(blend_slugs.contains(&"hard_mix"));

    // 2. Canonical per-photo seed consistency across relative vs absolute paths and moved folders
    let abs_a = photo_a.to_str().unwrap();
    let abs_b = photo_b.to_str().unwrap();
    let rel_out = Command::new(env!("CARGO_BIN_EXE_rd"))
        .current_dir(&dir_a)
        .env("XDG_CONFIG_HOME", &xdg)
        .args([
            "--format",
            "json",
            "look",
            "apply",
            "portra_400_cotton",
            "IMG_0042.png",
            "--per-photo-seed",
            "--salt",
            "90071992547409931",
            "--dry-run",
        ])
        .output()
        .expect("run relative rd look apply");
    assert!(rel_out.status.success());
    let rel_json: Value = serde_json::from_slice(&rel_out.stdout).unwrap();
    assert_eq!(rel_json["dry_run"], true);
    assert!(
        PhotoMeta::load_sidecar(&photo_a).unwrap().is_none(),
        "--dry-run must not write sidecar"
    );
    let rel_item = &rel_json["data"]["items"][0];
    assert!(rel_item["creative_layers"].as_array().unwrap().len() >= 3);
    let rel_seed_str = rel_item["seed_str"].as_str().unwrap().to_owned();
    assert_eq!(rel_seed_str, rel_item["look_seed_str"].as_str().unwrap());

    let (ok, abs_json) = rd_cmd(
        &xdg,
        &[
            "look",
            "apply",
            "portra_400_cotton",
            abs_b,
            "--per-photo-seed",
            "--salt",
            "90071992547409931",
            "--dry-run",
        ],
    );
    assert!(ok, "{abs_json}");
    assert_eq!(
        abs_json["data"]["items"][0]["seed_str"].as_str().unwrap(),
        rel_seed_str,
        "identical filenames in different dirs / relative vs absolute paths must resolve identical seeds"
    );

    // 3. Apply look, run `rd look macro`, and inspect active macros with `rd look show <photo>`
    let (ok, applied) = rd_cmd(
        &xdg,
        &["look", "apply", "portra_400_cotton", abs_a, "--seed", "777"],
    );
    assert!(ok, "{applied}");
    assert_eq!(applied["data"]["items"][0]["seed_str"], "777");

    let (ok, macro_res) = rd_cmd(
        &xdg,
        &[
            "look", "macro", abs_a, "--target", "grain", "--value", "1.4",
        ],
    );
    assert!(ok, "{macro_res}");
    assert_eq!(macro_res["data"]["target"], "grain_amount");

    let (ok, int_res) = rd_cmd(
        &xdg,
        &[
            "look",
            "macro",
            abs_a,
            "--target",
            "look-intensity",
            "--value",
            "0.6",
        ],
    );
    assert!(ok, "{int_res}");
    assert_eq!(int_res["data"]["target"], "look_intensity");
    assert_eq!(
        PhotoMeta::load_sidecar(&photo_a)
            .unwrap()
            .unwrap()
            .recipe
            .active_look
            .unwrap()
            .intensity,
        0.6
    );

    let (ok, show_photo) = rd_cmd(&xdg, &["look", "show", abs_a]);
    assert!(ok, "{show_photo}");
    assert!(!show_photo["data"]["macros"].as_array().unwrap().is_empty());

    let (ok, show_look) = rd_cmd(&xdg, &["look", "show", "cinestill_800t_halation"]);
    assert!(ok, "{show_look}");
    assert!(!show_look["data"]["macros"].as_array().unwrap().is_empty());

    // 4. Built-in ID collision rejection + `--auto-suffix` + `user_texture_dependencies` in export
    let (ok_coll, _) = rd_cmd(
        &xdg,
        &[
            "look",
            "save",
            abs_a,
            "--name",
            "Portra 400 Cotton",
            "--id",
            "portra_400_cotton",
        ],
    );
    assert!(!ok_coll, "saving under built-in ID must fail by default");

    let (ok, tex_imp) = rd_cmd(
        &xdg,
        &[
            "creative",
            "textures",
            "import",
            custom_tex.to_str().unwrap(),
            "--name",
            "custom_rag",
        ],
    );
    assert!(ok, "{tex_imp}");

    // Add Special-8 layer (`hard-mix`) with Blend-If and user:* texture
    let (ok, add_fx) = rd_cmd(
        &xdg,
        &[
            "fx",
            "add",
            abs_a,
            "--type",
            "texture_stack",
            "--id",
            "s8_layer",
            "--texture",
            "user:custom_rag",
            "--blend",
            "hard-mix",
            "--fill",
            "0.3",
            "--blend-if",
            "0.05,0.20,0.85,0.95",
        ],
    );
    assert!(ok, "{add_fx}");
    assert_eq!(add_fx["data"]["layer"]["blend_mode"], "hard_mix");

    let (ok, saved_suffix) = rd_cmd(
        &xdg,
        &[
            "look",
            "save",
            abs_a,
            "--name",
            "Portra 400 Cotton",
            "--id",
            "portra_400_cotton",
            "--auto-suffix",
        ],
    );
    assert!(ok, "{saved_suffix}");
    let saved_id = saved_suffix["data"]["id"].as_str().unwrap().to_owned();
    assert_ne!(saved_id, "portra_400_cotton");

    let export_path = tmp.join("deps.rlook.json");
    let (ok, exp) = rd_cmd(
        &xdg,
        &[
            "look",
            "export",
            &saved_id,
            "-o",
            export_path.to_str().unwrap(),
        ],
    );
    assert!(ok, "{exp}");
    assert_eq!(
        exp["data"]["user_texture_dependencies"],
        json!(["user:custom_rag"])
    );

    // 5. Clear Blend-If via `rd edit --patch` with `null` AND parse u64 string seed > 2^53
    let big_seed = "18446744073709551615";
    let patch_json = json!({
        "look_seed": big_seed,
        "creative_ops": [
            { "op": "update", "id": "s8_layer", "blend_if_underlying": null, "blend_mode": "vivid_light" }
        ]
    })
    .to_string();
    let (ok, ed) = rd_cmd(&xdg, &["edit", abs_a, "--patch", &patch_json]);
    assert!(ok, "{ed}");
    let after_meta = PhotoMeta::load_sidecar(&photo_a).unwrap().unwrap();
    assert_eq!(after_meta.recipe.look_seed, u64::MAX);
    let s8 = after_meta
        .recipe
        .creative_layers
        .iter()
        .find(|l| l.id == "s8_layer")
        .unwrap();
    assert!(
        s8.blend_if_underlying.is_none(),
        "blend_if_underlying: null patch must clear Blend-If"
    );
    assert_eq!(s8.blend_mode, rune_editor_core::BlendMode::VividLight);

    // 6. Unknown key in creative_ops update patch must be rejected strictly
    let bad_patch = json!({
        "creative_ops": [
            { "op": "update", "id": "s8_layer", "bogus_key": 123 }
        ]
    })
    .to_string();
    let (ok_bad, _) = rd_cmd(&xdg, &["edit", abs_a, "--patch", &bad_patch]);
    assert!(!ok_bad, "unknown key in creative_ops patch must fail");

    // 7. Clear Blend-If via `rd fx update --blend-if clear`
    let idx = after_meta
        .recipe
        .creative_layers
        .iter()
        .position(|l| l.id == "s8_layer")
        .unwrap()
        .to_string();
    let (ok, _) = rd_cmd(
        &xdg,
        &[
            "fx",
            "update",
            abs_a,
            "--index",
            &idx,
            "--blend",
            "linear-light",
            "--blend-if",
            "0.1,0.2,0.8,0.9",
        ],
    );
    assert!(ok);
    let (ok, cleared) = rd_cmd(
        &xdg,
        &[
            "fx",
            "update",
            abs_a,
            "--index",
            &idx,
            "--blend-if",
            "clear",
        ],
    );
    assert!(ok, "{cleared}");
    assert!(cleared["data"]["layer"]["blend_if_underlying"].is_null());

    let _ = std::fs::remove_dir_all(&tmp);
}
