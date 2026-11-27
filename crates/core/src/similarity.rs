//! Capture One-style "Group Similar" culling: perceptual difference hashes (dHash) on small
//! thumbnails plus capture-time proximity, merged with union-find into near-duplicate stacks.
//!
//! The module is image-decoder agnostic: callers pass tightly packed RGBA8 thumbnail pixels
//! (any size ≥ 9×8 is fine; 64 px long edge is plenty) and an optional capture timestamp.
//!
//! Two frames are linked when **both** hold:
//! * Hamming distance of their 64-bit dHashes `<= threshold` (default
//!   [`DEFAULT_HASH_THRESHOLD`] = 10 of 64 bits), and
//! * their capture times differ by `<= max_time_gap_secs` (default
//!   [`DEFAULT_MAX_TIME_GAP_SECS`] = 30 s) — skipped when either time is unknown or the gap is
//!   disabled (`None`).
//!
//! Groups are the connected components (transitive) of that relation; singletons are not
//! reported as groups.

use serde::{Deserialize, Serialize};

/// Default maximum dHash Hamming distance (bits out of 64) for two frames to be "similar".
pub const DEFAULT_HASH_THRESHOLD: u32 = 10;
/// Default maximum capture-time gap in seconds between linked frames.
pub const DEFAULT_MAX_TIME_GAP_SECS: f64 = 30.0;
/// Maximum number of frames grouped in one call (guards O(n²) pair checks).
pub const MAX_SIMILARITY_ITEMS: usize = 20_000;

/// Perceptual fingerprint of one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimilarityItem {
    /// 64-bit difference hash ([`dhash_rgba8`]).
    pub hash: u64,
    /// Capture time in seconds (any consistent epoch), when known.
    pub capture_secs: Option<i64>,
}

/// Grouping options.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimilarityOptions {
    pub threshold: u32,
    /// `None` disables the capture-time gate.
    pub max_time_gap_secs: Option<f64>,
}

impl Default for SimilarityOptions {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_HASH_THRESHOLD,
            max_time_gap_secs: Some(DEFAULT_MAX_TIME_GAP_SECS),
        }
    }
}

/// Rec.709 luma of an sRGB8 pixel (`0..=255` scale, gamma-encoded — fine for hashing).
#[inline]
fn luma8(px: &[u8]) -> f32 {
    0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2])
}

/// Area-averages an RGBA8 image down to a `gw × gh` luma grid.
fn luma_grid(rgba: &[u8], width: u32, height: u32, gw: usize, gh: usize) -> Option<Vec<f32>> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let mut sums = vec![0.0f32; gw * gh];
    let mut counts = vec![0u32; gw * gh];
    for y in 0..h {
        let gy = (y * gh / h).min(gh - 1);
        let row = &rgba[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let gx = (x * gw / w).min(gw - 1);
            let i = gy * gw + gx;
            sums[i] += luma8(&row[x * 4..x * 4 + 4]);
            counts[i] += 1;
        }
    }
    // Upsampled cells (image smaller than the grid) borrow the nearest source pixel.
    for gy in 0..gh {
        for gx in 0..gw {
            let i = gy * gw + gx;
            if counts[i] == 0 {
                let sx = (gx * w / gw).min(w - 1);
                let sy = (gy * h / gh).min(h - 1);
                sums[i] = luma8(&rgba[(sy * w + sx) * 4..(sy * w + sx) * 4 + 4]);
                counts[i] = 1;
            }
        }
    }
    Some(
        sums.iter()
            .zip(&counts)
            .map(|(s, c)| s / *c as f32)
            .collect(),
    )
}

/// 64-bit horizontal difference hash: downsample to 9×8 luma, bit = `left > right`.
///
/// Returns `None` for empty / truncated buffers.
pub fn dhash_rgba8(rgba: &[u8], width: u32, height: u32) -> Option<u64> {
    let g = luma_grid(rgba, width, height, 9, 8)?;
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash <<= 1;
            if g[y * 9 + x] > g[y * 9 + x + 1] {
                hash |= 1;
            }
        }
    }
    Some(hash)
}

/// Hamming distance between two hashes.
#[inline]
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Parses an EXIF `DateTimeOriginal` (`YYYY:MM:DD HH:MM:SS`, also accepts `-`/`T` separators)
/// into seconds since 1970-01-01 (naive local time; only differences matter).
pub fn parse_exif_datetime(raw: &str) -> Option<i64> {
    let t = raw.trim();
    // Fields are sliced by byte offset below: require an ASCII prefix (untrusted EXIF input).
    if t.len() < 19 || !t.as_bytes()[..19].is_ascii() {
        return None;
    }
    let num = |s: &str| s.parse::<i64>().ok();
    let (y, mo, d) = (num(&t[0..4])?, num(&t[5..7])?, num(&t[8..10])?);
    let (h, mi, s) = (num(&t[11..13])?, num(&t[14..16])?, num(&t[17..19])?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3_600 + mi * 60 + s)
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Returns `true` when `a` and `b` should be linked under `opts`.
pub fn is_similar(a: &SimilarityItem, b: &SimilarityItem, opts: &SimilarityOptions) -> bool {
    if hamming(a.hash, b.hash) > opts.threshold {
        return false;
    }
    match (opts.max_time_gap_secs, a.capture_secs, b.capture_secs) {
        (Some(gap), Some(ta), Some(tb)) => ((ta - tb).abs() as f64) <= gap.max(0.0),
        _ => true,
    }
}

/// Groups near-duplicate frames. Returns groups (≥ 2 members, member indices ascending),
/// ordered by their first member. Inputs beyond [`MAX_SIMILARITY_ITEMS`] are ignored.
pub fn group_similar(items: &[SimilarityItem], opts: &SimilarityOptions) -> Vec<Vec<usize>> {
    let n = items.len().min(MAX_SIMILARITY_ITEMS);
    let opts = SimilarityOptions {
        threshold: opts.threshold.min(64),
        max_time_gap_secs: opts.max_time_gap_secs.filter(|g| g.is_finite()),
    };
    let mut parent: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in (i + 1)..n {
            if is_similar(&items[i], &items[j], &opts) {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                if ri != rj {
                    parent[ri.max(rj)] = ri.min(rj);
                }
            }
        }
    }
    let mut buckets: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for i in 0..n {
        let r = find(&mut parent, i);
        buckets.entry(r).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = buckets.into_values().filter(|g| g.len() > 1).collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthetic RGBA8 test pattern: `kind` selects the scene, `shift` nudges brightness.
    fn synth(kind: u32, w: u32, h: u32, shift: i32, noise_seed: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        let mut rng = noise_seed.wrapping_mul(2_654_435_761).max(1);
        for y in 0..h {
            for x in 0..w {
                let fx = x as f32 / w as f32;
                let fy = y as f32 / h as f32;
                let v = match kind {
                    0 => fx * 255.0,                                                // horizontal ramp
                    1 => (1.0 - fx) * 255.0,                                        // reversed ramp
                    2 => (((fx * 6.0).floor() + (fy * 6.0).floor()) % 2.0) * 255.0, // checker
                    _ => ((fx - 0.5).hypot(fy - 0.5) * 360.0).min(255.0),           // radial
                };
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let noise = if noise_seed == 0 {
                    0
                } else {
                    (rng % 9) as i32 - 4
                };
                let c = (v as i32 + shift + noise).clamp(0, 255) as u8;
                out.extend_from_slice(&[c, c, c, 255]);
            }
        }
        out
    }

    fn item(kind: u32, shift: i32, seed: u32, t: Option<i64>) -> SimilarityItem {
        SimilarityItem {
            hash: dhash_rgba8(&synth(kind, 64, 48, shift, seed), 64, 48).unwrap(),
            capture_secs: t,
        }
    }

    #[test]
    fn dhash_is_stable_under_noise_and_exposure_but_separates_scenes() {
        let a = item(3, 0, 0, None).hash;
        let a_noisy = item(3, 12, 7, None).hash;
        let b = item(1, 0, 0, None).hash;
        let c = item(2, 0, 0, None).hash;
        assert!(hamming(a, a_noisy) <= 6, "{}", hamming(a, a_noisy));
        assert!(hamming(item(0, 0, 0, None).hash, b) > 32);
        assert!(hamming(a, c) > DEFAULT_HASH_THRESHOLD);
        // Resolution independence.
        let small = dhash_rgba8(&synth(3, 18, 16, 0, 0), 18, 16).unwrap();
        assert!(hamming(a, small) <= 8, "{}", hamming(a, small));
        assert!(dhash_rgba8(&[0; 8], 4, 4).is_none());
        assert!(dhash_rgba8(&[], 0, 0).is_none());
        // Tiny images upsample instead of failing.
        assert!(dhash_rgba8(&synth(0, 3, 2, 0, 0), 3, 2).is_some());
    }

    #[test]
    fn groups_by_hash_and_capture_time() {
        let items = vec![
            item(3, 0, 0, Some(1000)),  // 0 burst A
            item(1, 0, 0, Some(1001)),  // 1 different scene
            item(3, 6, 3, Some(1002)),  // 2 burst A
            item(3, -6, 5, Some(1004)), // 3 burst A
            item(2, 0, 0, Some(1010)),  // 4 checker
            item(2, 4, 9, Some(1011)),  // 5 checker
            item(3, 0, 0, Some(5000)),  // 6 same scene, hours later
        ];
        let groups = group_similar(&items, &SimilarityOptions::default());
        assert_eq!(groups, vec![vec![0, 2, 3], vec![4, 5]]);

        // Disabling the time gate merges the later re-shoot too.
        let no_time = SimilarityOptions {
            max_time_gap_secs: None,
            ..Default::default()
        };
        assert_eq!(group_similar(&items, &no_time)[0], vec![0, 2, 3, 6]);

        // Threshold 0 only keeps exact hash matches (identical frames 0 & 6 always qualify;
        // the unrelated scene 1 never does).
        let strict = SimilarityOptions {
            threshold: 0,
            max_time_gap_secs: None,
        };
        let strict_groups = group_similar(&items, &strict);
        assert!(
            strict_groups
                .iter()
                .any(|g| g.contains(&0) && g.contains(&6))
        );
        assert!(strict_groups.iter().all(|g| !g.contains(&1)));
        assert!(strict_groups.iter().all(|g| {
            g.iter()
                .all(|&i| hamming(items[i].hash, items[g[0]].hash) == 0)
        }));
        assert!(group_similar(&[], &SimilarityOptions::default()).is_empty());
    }

    #[test]
    fn exif_datetime_parsing() {
        let a = parse_exif_datetime("2026:11:27 05:35:00").unwrap();
        let b = parse_exif_datetime("2026-11-27T05:35:07").unwrap();
        assert_eq!(b - a, 7);
        assert_eq!(parse_exif_datetime("1970:01:01 00:00:00"), Some(0));
        let leap = parse_exif_datetime("2024:03:01 00:00:00").unwrap()
            - parse_exif_datetime("2024:02:28 00:00:00").unwrap();
        assert_eq!(leap, 2 * 86_400);
        assert!(parse_exif_datetime("garbage").is_none());
        assert!(parse_exif_datetime("2026:13:01 00:00:00").is_none());
    }

    /// Regression: EXIF date strings come from untrusted files; non-ASCII bytes straddling a
    /// field boundary must yield `None`, not a `str` char-boundary panic.
    #[test]
    fn exif_datetime_rejects_non_ascii_without_panicking() {
        for raw in [
            "2026:11:2\u{e9} 05:35:00",
            "2026:11:27 05:35:0\u{fffd}",
            "\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}",
            "2026:\u{1F4F7}:27 05:35:00",
        ] {
            assert_eq!(parse_exif_datetime(raw), None, "{raw:?}");
        }
    }
}
