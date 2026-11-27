//! Capture One-style per-tool presets: Tone Curve and Levels preset tables shared 1:1 by the
//! GUI (Curve / Levels panel preset pills), `rd edit --curve-preset/--levels-preset`,
//! `rd tool-preset`, and MCP `rune_interop` (`tool_preset_*`).
//!
//! Built-in presets live in static tables. User curve presets ("Save current curve as preset")
//! are stored as sparse JSON under `~/.config/rune-darkroom/curve_presets/<slug>.json`
//! (atomic temp-dotfile + `sync_all` + `rename` writes) and are addressed as `user:<slug>`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    CoreError, ToneCurves,
    curves::default_curve_points,
    patch::{CurveChannelPatch, LevelsPatch, RecipePatch, ScalarOp, ToneCurvesPatch},
    session::atomic_write_bytes,
    styles::sanitize_style_slug,
};

/// Prefix addressing a user-saved curve preset (`user:<slug>`).
pub const USER_CURVE_PRESET_PREFIX: &str = "user:";
/// Maximum user curve preset file size read from disk.
const MAX_USER_PRESET_BYTES: u64 = 256 * 1024;
/// Maximum control points per channel in a user curve preset.
const MAX_PRESET_POINTS: usize = 64;

/// A built-in Tone Curve preset. `None` channels are reset to identity when applied.
#[derive(Clone, Copy, Debug)]
pub struct CurvePreset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub rgb: &'static [[f32; 2]],
    pub red: Option<&'static [[f32; 2]]>,
    pub green: Option<&'static [[f32; 2]]>,
    pub blue: Option<&'static [[f32; 2]]>,
}

const IDENTITY: &[[f32; 2]] = &[[0.0, 0.0], [1.0, 1.0]];

/// Built-in Tone Curve presets (applied to `curves.*`; luma is always reset to identity).
pub const BUILTIN_CURVE_PRESETS: &[CurvePreset] = &[
    CurvePreset {
        id: "linear",
        label: "Linear",
        description: "Identity curve on every channel.",
        rgb: IDENTITY,
        red: None,
        green: None,
        blue: None,
    },
    CurvePreset {
        id: "medium_contrast",
        label: "Medium Contrast",
        description: "Gentle S-curve: deeper shadows, brighter highlights.",
        rgb: &[
            [0.0, 0.0],
            [0.25, 0.21],
            [0.5, 0.5],
            [0.75, 0.79],
            [1.0, 1.0],
        ],
        red: None,
        green: None,
        blue: None,
    },
    CurvePreset {
        id: "strong_contrast",
        label: "Strong Contrast",
        description: "Punchy S-curve for flat or hazy captures.",
        rgb: &[
            [0.0, 0.0],
            [0.25, 0.16],
            [0.5, 0.5],
            [0.75, 0.85],
            [1.0, 1.0],
        ],
        red: None,
        green: None,
        blue: None,
    },
    CurvePreset {
        id: "film_fade",
        label: "Film Fade",
        description: "Lifted blacks and softened whites like faded print film.",
        rgb: &[[0.0, 0.08], [0.3, 0.3], [0.7, 0.72], [1.0, 0.94]],
        red: None,
        green: None,
        blue: None,
    },
    CurvePreset {
        id: "matte",
        label: "Matte",
        description: "Strong black lift with a gentle shoulder for a matte finish.",
        rgb: &[[0.0, 0.14], [0.2, 0.22], [0.5, 0.5], [1.0, 0.97]],
        red: None,
        green: None,
        blue: None,
    },
    CurvePreset {
        id: "cross_process",
        label: "Cross-Process",
        description: "Opposing per-channel curves: cyan-blue shadows, yellow-green highlights.",
        rgb: &[[0.0, 0.0], [0.25, 0.22], [0.75, 0.78], [1.0, 1.0]],
        red: Some(&[[0.0, 0.0], [0.25, 0.2], [0.75, 0.82], [1.0, 1.0]]),
        green: Some(&[[0.0, 0.0], [0.25, 0.24], [0.75, 0.8], [1.0, 1.0]]),
        blue: Some(&[[0.0, 0.1], [0.25, 0.3], [0.75, 0.68], [1.0, 0.86]]),
    },
    CurvePreset {
        id: "brighten",
        label: "Brighten",
        description: "Lifts midtones while anchoring black and white.",
        rgb: &[[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]],
        red: None,
        green: None,
        blue: None,
    },
    CurvePreset {
        id: "darken",
        label: "Darken",
        description: "Lowers midtones while anchoring black and white.",
        rgb: &[[0.0, 0.0], [0.5, 0.4], [1.0, 1.0]],
        red: None,
        green: None,
        blue: None,
    },
];

/// A built-in master Levels preset (per-channel levels are reset when applied).
#[derive(Clone, Copy, Debug)]
pub struct LevelsPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub in_black: f32,
    pub in_mid: f32,
    pub in_white: f32,
    pub out_black: f32,
    pub out_white: f32,
}

/// Built-in Levels presets.
pub const BUILTIN_LEVELS_PRESETS: &[LevelsPreset] = &[
    LevelsPreset {
        id: "neutral",
        label: "Neutral",
        description: "Identity levels on every channel.",
        in_black: 0.0,
        in_mid: 0.0,
        in_white: 1.0,
        out_black: 0.0,
        out_white: 1.0,
    },
    LevelsPreset {
        id: "expand_range",
        label: "Expand Range",
        description: "Clips 4% at each end for extra punch.",
        in_black: 0.04,
        in_mid: 0.0,
        in_white: 0.96,
        out_black: 0.0,
        out_white: 1.0,
    },
    LevelsPreset {
        id: "crush_blacks",
        label: "Crush Blacks",
        description: "Sets the input black point to 8%.",
        in_black: 0.08,
        in_mid: 0.0,
        in_white: 1.0,
        out_black: 0.0,
        out_white: 1.0,
    },
    LevelsPreset {
        id: "faded_print",
        label: "Faded Print",
        description: "Compresses output to 7%..93% for a printed-matte look.",
        in_black: 0.0,
        in_mid: 0.0,
        in_white: 1.0,
        out_black: 0.07,
        out_white: 0.93,
    },
    LevelsPreset {
        id: "brighten_mids",
        label: "Brighten Mids",
        description: "Midtone gamma lift (in_mid +0.25).",
        in_black: 0.0,
        in_mid: 0.25,
        in_white: 1.0,
        out_black: 0.0,
        out_white: 1.0,
    },
    LevelsPreset {
        id: "darken_mids",
        label: "Darken Mids",
        description: "Midtone gamma drop (in_mid −0.25).",
        in_black: 0.0,
        in_mid: -0.25,
        in_white: 1.0,
        out_black: 0.0,
        out_white: 1.0,
    },
];

/// Finds a built-in curve preset by id (case-insensitive, `-`/space tolerant).
pub fn find_curve_preset(id: &str) -> Option<&'static CurvePreset> {
    let norm = normalize_id(id);
    BUILTIN_CURVE_PRESETS.iter().find(|p| p.id == norm)
}

/// Finds a built-in levels preset by id (case-insensitive, `-`/space tolerant).
pub fn find_levels_preset(id: &str) -> Option<&'static LevelsPreset> {
    let norm = normalize_id(id);
    BUILTIN_LEVELS_PRESETS.iter().find(|p| p.id == norm)
}

fn normalize_id(id: &str) -> String {
    id.trim().to_ascii_lowercase().replace(['-', ' '], "_")
}

/// A user-saved Tone Curve preset (all five channels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserCurvePreset {
    pub name: String,
    #[serde(default)]
    pub curves: ToneCurves,
}

/// Default user curve preset directory (`~/.config/rune-darkroom/curve_presets`).
pub fn default_curve_presets_dir() -> PathBuf {
    crate::styles::default_styles_dir()
        .parent()
        .map(|p| p.join("curve_presets"))
        .unwrap_or_else(|| PathBuf::from(".rune-darkroom-curve-presets"))
}

fn sanitize_points(pts: &[[f32; 2]], key: &str) -> Result<Vec<[f32; 2]>, CoreError> {
    if pts.len() < 2 || pts.len() > MAX_PRESET_POINTS {
        return Err(CoreError::Validation(format!(
            "Curve preset channel {key} needs 2..={MAX_PRESET_POINTS} points"
        )));
    }
    let mut out = Vec::with_capacity(pts.len());
    for [x, y] in pts {
        if !x.is_finite() || !y.is_finite() {
            return Err(CoreError::Validation(format!(
                "Curve preset channel {key} has a non-finite point"
            )));
        }
        out.push([x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)]);
    }
    out.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Ok(out)
}

fn sanitize_curves(c: &ToneCurves) -> Result<ToneCurves, CoreError> {
    Ok(ToneCurves {
        rgb: sanitize_points(&c.rgb, "rgb")?,
        luma: sanitize_points(&c.luma, "luma")?,
        red: sanitize_points(&c.red, "red")?,
        green: sanitize_points(&c.green, "green")?,
        blue: sanitize_points(&c.blue, "blue")?,
    })
}

/// Atomically saves `curves` as user curve preset `name` in `dir`.
///
/// Refuses to replace an existing preset unless `overwrite` is `true`.
pub fn save_user_curve_preset_in_dir(
    dir: &Path,
    name: &str,
    curves: &ToneCurves,
    overwrite: bool,
) -> Result<PathBuf, CoreError> {
    let slug = sanitize_style_slug(name)?;
    let path = dir.join(format!("{slug}.json"));
    if path.exists() && !overwrite {
        return Err(CoreError::Validation(format!(
            "Curve preset '{slug}' already exists (pass overwrite to replace it)"
        )));
    }
    let preset = UserCurvePreset {
        name: name.trim().chars().take(96).collect(),
        curves: sanitize_curves(curves)?,
    };
    std::fs::create_dir_all(dir)?;
    atomic_write_bytes(&path, serde_json::to_string_pretty(&preset)?.as_bytes())?;
    Ok(path)
}

/// Loads user curve preset `name_or_slug` from `dir`.
pub fn load_user_curve_preset_in_dir(
    dir: &Path,
    name_or_slug: &str,
) -> Result<UserCurvePreset, CoreError> {
    let slug = sanitize_style_slug(name_or_slug)?;
    let path = dir.join(format!("{slug}.json"));
    let meta = std::fs::metadata(&path)
        .map_err(|_| CoreError::Validation(format!("User curve preset '{slug}' not found")))?;
    if meta.len() > MAX_USER_PRESET_BYTES {
        return Err(CoreError::Validation(format!(
            "User curve preset '{slug}' is too large"
        )));
    }
    let mut preset: UserCurvePreset = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    preset.curves = sanitize_curves(&preset.curves)?;
    Ok(preset)
}

/// Lists user curve presets in `dir` (`(slug, preset)`), sorted by slug.
pub fn list_user_curve_presets_in_dir(dir: &Path) -> Vec<(String, UserCurvePreset)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, UserCurvePreset)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let slug = name.strip_suffix(".json")?;
            if slug.starts_with('.') {
                return None;
            }
            load_user_curve_preset_in_dir(dir, slug)
                .ok()
                .map(|p| (slug.to_owned(), p))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Resolves `id` (built-in id, `user:<slug>`, or a bare user slug) into full [`ToneCurves`].
pub fn resolve_curve_preset(id: &str, user_dir: &Path) -> Result<ToneCurves, CoreError> {
    if let Some(p) = find_curve_preset(id) {
        let pts = |c: Option<&[[f32; 2]]>| c.unwrap_or(IDENTITY).to_vec();
        return Ok(ToneCurves {
            rgb: p.rgb.to_vec(),
            luma: default_curve_points(),
            red: pts(p.red),
            green: pts(p.green),
            blue: pts(p.blue),
        });
    }
    let slug = id
        .trim()
        .strip_prefix(USER_CURVE_PRESET_PREFIX)
        .unwrap_or(id.trim());
    load_user_curve_preset_in_dir(user_dir, slug)
        .map(|p| p.curves)
        .map_err(|_| {
            CoreError::Validation(format!(
                "Unknown curve preset '{id}'. Built-ins: {}; or `user:<slug>`.",
                BUILTIN_CURVE_PRESETS
                    .iter()
                    .map(|p| p.id)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

/// Builds the sparse [`RecipePatch`] that applies curve preset `id` (all 5 channels).
pub fn curve_preset_patch(id: &str, user_dir: &Path) -> Result<RecipePatch, CoreError> {
    let c = resolve_curve_preset(id, user_dir)?;
    Ok(RecipePatch {
        curves: Some(ToneCurvesPatch {
            rgb: Some(CurveChannelPatch::Set(c.rgb)),
            luma: Some(CurveChannelPatch::Set(c.luma)),
            red: Some(CurveChannelPatch::Set(c.red)),
            green: Some(CurveChannelPatch::Set(c.green)),
            blue: Some(CurveChannelPatch::Set(c.blue)),
        }),
        ..Default::default()
    })
}

/// Builds the sparse [`RecipePatch`] that applies levels preset `id` (master values, per-channel reset).
pub fn levels_preset_patch(id: &str) -> Result<RecipePatch, CoreError> {
    let p = find_levels_preset(id).ok_or_else(|| {
        CoreError::Validation(format!(
            "Unknown levels preset '{id}'. Built-ins: {}",
            BUILTIN_LEVELS_PRESETS
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })?;
    Ok(RecipePatch {
        levels: Some(LevelsPatch {
            reset: Some(true),
            in_black: Some(ScalarOp::Set(p.in_black)),
            in_mid: Some(ScalarOp::Set(p.in_mid)),
            in_white: Some(ScalarOp::Set(p.in_white)),
            out_black: Some(ScalarOp::Set(p.out_black)),
            out_white: Some(ScalarOp::Set(p.out_white)),
            ..Default::default()
        }),
        ..Default::default()
    })
}

/// Merges optional curve/levels preset patches into `patch` (preset fields win).
pub fn merge_tool_preset_patches(
    patch: &mut RecipePatch,
    curve_preset: Option<&str>,
    levels_preset: Option<&str>,
    user_dir: &Path,
) -> Result<(), CoreError> {
    if let Some(id) = curve_preset {
        patch.curves = curve_preset_patch(id, user_dir)?.curves;
    }
    if let Some(id) = levels_preset {
        patch.levels = levels_preset_patch(id)?.levels;
    }
    Ok(())
}

/// JSON catalog of all tool presets (built-in curve + levels, plus user curve presets in `user_dir`).
pub fn tool_presets_json(user_dir: &Path) -> Value {
    json!({
        "curve": BUILTIN_CURVE_PRESETS.iter().map(|p| json!({
            "id": p.id,
            "label": p.label,
            "description": p.description,
            "per_channel": p.red.is_some() || p.green.is_some() || p.blue.is_some(),
        })).collect::<Vec<_>>(),
        "levels": BUILTIN_LEVELS_PRESETS.iter().map(|p| json!({
            "id": p.id,
            "label": p.label,
            "description": p.description,
            "in_black": p.in_black,
            "in_mid": p.in_mid,
            "in_white": p.in_white,
            "out_black": p.out_black,
            "out_white": p.out_white,
        })).collect::<Vec<_>>(),
        "user_curve": list_user_curve_presets_in_dir(user_dir).into_iter().map(|(slug, p)| json!({
            "id": format!("{USER_CURVE_PRESET_PREFIX}{slug}"),
            "label": p.name,
        })).collect::<Vec<_>>(),
        "user_curve_dir": user_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DevelopRecipe;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "rune-tool-presets-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn builtin_tables_are_valid_and_unique() {
        let mut ids: Vec<&str> = BUILTIN_CURVE_PRESETS.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), BUILTIN_CURVE_PRESETS.len());
        for p in BUILTIN_CURVE_PRESETS {
            for ch in [Some(p.rgb), p.red, p.green, p.blue].into_iter().flatten() {
                assert!(ch.len() >= 2);
                assert!(ch.windows(2).all(|w| w[0][0] < w[1][0]), "{} sorted", p.id);
                assert!(ch.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
            }
        }
        for p in BUILTIN_LEVELS_PRESETS {
            let mut r = DevelopRecipe::default();
            levels_preset_patch(p.id)
                .unwrap()
                .apply_to(&mut r, None)
                .unwrap();
            assert!((r.levels.in_black - p.in_black).abs() < 1e-6, "{}", p.id);
            assert!((r.levels.out_white - p.out_white).abs() < 1e-6, "{}", p.id);
        }
    }

    #[test]
    fn curve_preset_patch_applies_all_channels_and_linear_resets() {
        let dir = tmp("apply");
        let mut r = DevelopRecipe::default();
        curve_preset_patch("Cross-Process", &dir)
            .unwrap()
            .apply_to(&mut r, None)
            .unwrap();
        assert_eq!(r.curves.blue[0], [0.0, 0.1]);
        assert!(!r.curves.is_identity());
        curve_preset_patch("linear", &dir)
            .unwrap()
            .apply_to(&mut r, None)
            .unwrap();
        assert!(r.curves.is_identity());
        assert!(curve_preset_patch("nope", &dir).is_err());
        assert!(levels_preset_patch("nope").is_err());
    }

    #[test]
    fn user_curve_presets_round_trip_and_never_overwrite_by_default() {
        let dir = tmp("user");
        let curves = ToneCurves {
            rgb: vec![[0.0, 0.05], [0.5, 0.55], [1.0, 0.95]],
            ..ToneCurves::default()
        };
        let p = save_user_curve_preset_in_dir(&dir, "My Fade", &curves, false).unwrap();
        assert!(p.ends_with("my_fade.json"));
        assert!(save_user_curve_preset_in_dir(&dir, "My Fade", &curves, false).is_err());
        assert!(save_user_curve_preset_in_dir(&dir, "../escape", &curves, false).is_err());
        let listed = list_user_curve_presets_in_dir(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(resolve_curve_preset("user:my_fade", &dir).unwrap(), curves);
        assert_eq!(resolve_curve_preset("my_fade", &dir).unwrap(), curves);
        let catalog = tool_presets_json(&dir);
        assert_eq!(catalog["user_curve"][0]["id"], "user:my_fade");
        let mut patch = RecipePatch::default();
        merge_tool_preset_patches(&mut patch, Some("user:my_fade"), Some("faded_print"), &dir)
            .unwrap();
        let mut r = DevelopRecipe::default();
        patch.apply_to(&mut r, None).unwrap();
        assert_eq!(r.curves.rgb, curves.rgb);
        assert!((r.levels.out_black - 0.07).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
