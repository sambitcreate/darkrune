//! Shared "Group Similar" fingerprinting for GUI, `rd cull --group-similar`, and MCP
//! `rune_interop` `group_similar`: fast 64 px thumbnails → dHash, EXIF `DateTimeOriginal`
//! (falling back to file modification time) → capture seconds, then
//! [`rune_editor_core::similarity::group_similar`].

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;
use rune_editor_core::similarity::{
    SimilarityItem, SimilarityOptions, dhash_rgba8, group_similar, parse_exif_datetime,
};
use serde::Serialize;

use crate::exif::extract_exif_from_path;
use crate::folder::load_thumbnail;

/// Thumbnail long edge used for hashing.
const HASH_THUMB_EDGE: u32 = 64;

/// Where a frame's capture time came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureTimeSource {
    Exif,
    FileModified,
    Unknown,
}

/// Fingerprint of one photo on disk.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PhotoFingerprint {
    pub path: PathBuf,
    /// `None` when the thumbnail could not be decoded (never grouped).
    pub hash: Option<u64>,
    pub capture_secs: Option<i64>,
    pub time_source: CaptureTimeSource,
}

/// Similar-frame stack (paths in input order; the first is the stack representative).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SimilarStack {
    pub members: Vec<PathBuf>,
    /// Indices into the input path slice.
    pub indices: Vec<usize>,
}

fn capture_time(path: &Path) -> (Option<i64>, CaptureTimeSource) {
    if let Some(t) = extract_exif_from_path(path)
        .and_then(|e| e.date_taken)
        .and_then(|d| parse_exif_datetime(&d))
    {
        return (Some(t), CaptureTimeSource::Exif);
    }
    match std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    {
        Some(d) => (
            Some(i64::try_from(d.as_secs()).unwrap_or(i64::MAX)),
            CaptureTimeSource::FileModified,
        ),
        None => (None, CaptureTimeSource::Unknown),
    }
}

/// Fingerprints one photo (thumbnail dHash + capture time).
pub fn fingerprint_photo(path: &Path) -> PhotoFingerprint {
    let hash = load_thumbnail(path, HASH_THUMB_EDGE)
        .ok()
        .and_then(|t| dhash_rgba8(&t.rgba, t.width, t.height));
    let (capture_secs, time_source) = capture_time(path);
    PhotoFingerprint {
        path: path.to_path_buf(),
        hash,
        capture_secs,
        time_source,
    }
}

/// Fingerprints `paths` in parallel (order preserved).
pub fn fingerprint_photos(paths: &[PathBuf]) -> Vec<PhotoFingerprint> {
    paths.par_iter().map(|p| fingerprint_photo(p)).collect()
}

/// Groups already-computed fingerprints; frames without a hash are never grouped.
pub fn group_fingerprints(fps: &[PhotoFingerprint], opts: &SimilarityOptions) -> Vec<SimilarStack> {
    let hashed: Vec<usize> = (0..fps.len()).filter(|&i| fps[i].hash.is_some()).collect();
    let items: Vec<SimilarityItem> = hashed
        .iter()
        .map(|&i| SimilarityItem {
            hash: fps[i].hash.unwrap_or_default(),
            capture_secs: fps[i].capture_secs,
        })
        .collect();
    group_similar(&items, opts)
        .into_iter()
        .map(|g| {
            let indices: Vec<usize> = g.into_iter().map(|k| hashed[k]).collect();
            SimilarStack {
                members: indices.iter().map(|&i| fps[i].path.clone()).collect(),
                indices,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_synthetic_burst_on_disk() {
        let dir = std::env::temp_dir().join(format!("rune-similar-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, f: &dyn Fn(u32, u32) -> u8| {
            let img = image::RgbImage::from_fn(96, 64, |x, y| {
                let v = f(x, y);
                image::Rgb([v, v, v])
            });
            let p = dir.join(name);
            img.save(&p).unwrap();
            p
        };
        let ramp = |x: u32, _y: u32| (x * 255 / 95) as u8;
        let ramp_bright = |x: u32, _y: u32| ((x * 255 / 95) as u8).saturating_add(10);
        let checker = |x: u32, y: u32| {
            if (x / 16 + y / 16).is_multiple_of(2) {
                20
            } else {
                230
            }
        };
        let paths = vec![
            write("a1.png", &ramp),
            write("b.png", &checker),
            write("a2.png", &ramp_bright),
            dir.join("missing.png"),
        ];
        let fps = fingerprint_photos(&paths);
        assert!(fps[0].hash.is_some() && fps[3].hash.is_none());
        assert_ne!(fps[0].time_source, CaptureTimeSource::Unknown);
        let stacks = group_fingerprints(&fps, &SimilarityOptions::default());
        assert_eq!(stacks.len(), 1);
        assert_eq!(stacks[0].indices, vec![0, 2]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
