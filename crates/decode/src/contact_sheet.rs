//! Contact sheet export: renders N developed photos as a labelled grid into one JPEG / PNG /
//! TIFF / WebP file through the shared export path (`render_developed_srgb_f32` for every cell,
//! the same output color space + embedded ICC profile, and an atomic temp-dotfile + `sync_all` +
//! `rename` write guarded by [`guard_not_source`]).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageBuffer, ImageFormat, Rgb};
use rayon::prelude::*;
use rune_editor_core::DevelopRecipe;
use rune_editor_core::export_output::OutputScale;
use serde::{Deserialize, Serialize};

use crate::DecodeError;
use crate::export::{
    ExportFormat, ExportOptions, TextWatermark, guard_not_source, render_developed_srgb_f32,
};

/// Maximum photos per contact sheet.
pub const MAX_CONTACT_SHEET_ITEMS: usize = 500;
/// Maximum contact sheet canvas size in pixels.
pub const MAX_CONTACT_SHEET_PIXELS: u64 = 150_000_000;

/// Caption printed under every contact sheet cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetCaption {
    None,
    #[default]
    Filename,
    /// Filename plus star rating (`N/5`).
    FilenameRating,
}

impl SheetCaption {
    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "none" | "off" => Some(Self::None),
            "filename" | "name" => Some(Self::Filename),
            "filename_rating" | "rating" => Some(Self::FilenameRating),
            _ => None,
        }
    }
}

const fn default_columns() -> u32 {
    4
}

const fn default_cell_px() -> u32 {
    360
}

/// Contact sheet layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactSheetOptions {
    /// Grid columns (`1..=12`, default `4`).
    #[serde(default = "default_columns")]
    pub columns: u32,
    /// Square cell size in pixels (`64..=1600`, default `360`).
    #[serde(default = "default_cell_px")]
    pub cell_px: u32,
    pub caption: SheetCaption,
    /// Optional sheet title (≤ 96 characters).
    pub title: String,
}

impl Default for ContactSheetOptions {
    fn default() -> Self {
        Self {
            columns: default_columns(),
            cell_px: default_cell_px(),
            caption: SheetCaption::Filename,
            title: String::new(),
        }
    }
}

impl ContactSheetOptions {
    /// Returns an error when columns / cell size are out of range.
    pub fn validated(&self) -> Result<Self, DecodeError> {
        if !(1..=12).contains(&self.columns) {
            return Err(DecodeError::InvalidPath(format!(
                "Contact sheet columns must be within 1..=12 (got {})",
                self.columns
            )));
        }
        if !(64..=1600).contains(&self.cell_px) {
            return Err(DecodeError::InvalidPath(format!(
                "Contact sheet cell size must be within 64..=1600 px (got {})",
                self.cell_px
            )));
        }
        let mut out = self.clone();
        out.title = self
            .title
            .chars()
            .filter(|c| !c.is_control())
            .take(96)
            .collect();
        Ok(out)
    }
}

/// One photo on a contact sheet.
#[derive(Clone, Debug)]
pub struct ContactSheetEntry {
    pub path: PathBuf,
    pub recipe: DevelopRecipe,
    pub rating: u8,
}

/// Summary of a written contact sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContactSheetResult {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub rendered: usize,
    /// `(path, error)` for photos that failed to decode (drawn as empty cells).
    pub failed: Vec<(PathBuf, String)>,
}

struct Layout {
    cols: usize,
    cell: usize,
    margin: usize,
    gap: usize,
    caption_h: usize,
    title_h: usize,
    width: usize,
    height: usize,
}

fn layout(n: usize, sheet: &ContactSheetOptions) -> Result<Layout, DecodeError> {
    let cols = (sheet.columns as usize).min(n).max(1);
    let rows = n.div_ceil(cols);
    let cell = sheet.cell_px as usize;
    let margin = (cell / 8).max(8);
    let gap = (cell / 16).max(4);
    let caption_h = if sheet.caption == SheetCaption::None {
        0
    } else {
        (cell / 8).max(14)
    };
    let title_h = if sheet.title.trim().is_empty() {
        0
    } else {
        (cell / 5).max(24)
    };
    let width = 2 * margin + cols * cell + (cols - 1) * gap;
    let height = 2 * margin + title_h + rows * (cell + caption_h) + (rows - 1) * gap;
    if width as u64 * height as u64 > MAX_CONTACT_SHEET_PIXELS {
        return Err(DecodeError::InvalidPath(format!(
            "Contact sheet would be {width}×{height} px (limit {MAX_CONTACT_SHEET_PIXELS} pixels); reduce cell size or photo count"
        )));
    }
    Ok(Layout {
        cols,
        cell,
        margin,
        gap,
        caption_h,
        title_h,
        width,
        height,
    })
}

/// A rendered cell (`width`, `height`, linear output pixels) or the failure message.
type CellRender = Result<(u32, u32, Vec<[f32; 3]>), String>;

/// Draws `text` with the shared 5×7 bitmap font at integer `scale`, clipped to `max_w`.
#[allow(clippy::too_many_arguments)]
fn draw_text(
    canvas: &mut [[f32; 3]],
    canvas_w: usize,
    x0: usize,
    y0: usize,
    max_w: usize,
    scale: usize,
    text: &str,
    color: [f32; 3],
) {
    let advance = 6 * scale;
    let max_chars = (max_w / advance.max(1)).max(1);
    let chars: Vec<char> = text.chars().collect();
    let shown: Vec<char> = if chars.len() > max_chars {
        let mut v: Vec<char> = chars[..max_chars.saturating_sub(2)].to_vec();
        v.extend(['.', '.']);
        v
    } else {
        chars
    };
    let canvas_h = canvas.len() / canvas_w.max(1);
    for (ci, ch) in shown.iter().enumerate() {
        let rows = crate::export::bitmap_glyph_5x7(*ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if bits & (1u8 << (4 - rx)) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let x = x0 + ci * advance + rx * scale + sx;
                        let y = y0 + ry * scale + sy;
                        if x < canvas_w && y < canvas_h {
                            canvas[y * canvas_w + x] = color;
                        }
                    }
                }
            }
        }
    }
}

fn caption_for(entry: &ContactSheetEntry, mode: SheetCaption) -> String {
    let name = entry
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match mode {
        SheetCaption::None => String::new(),
        SheetCaption::Filename => name,
        SheetCaption::FilenameRating => format!("{name}  {}/5", entry.rating.min(5)),
    }
}

fn format_matches_extension(format: ExportFormat, dest: &Path) -> bool {
    let ext = dest
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match format {
        ExportFormat::Jpeg { .. } => ext == "jpg" || ext == "jpeg",
        ExportFormat::Png8 | ExportFormat::Png16 => ext == "png",
        ExportFormat::Tiff16 => ext == "tif" || ext == "tiff",
        ExportFormat::WebP => ext == "webp",
        ExportFormat::Psd8 | ExportFormat::Psd16 => ext == "psd",
    }
}

/// Renders `entries` as a labelled grid and writes it atomically to `dest`.
///
/// `output` supplies the container format, output color space and ICC embedding; each cell is
/// developed through the shared export renderer at the cell size. Photos that fail to decode are
/// reported in [`ContactSheetResult::failed`] and left as empty cells.
pub fn export_contact_sheet(
    entries: &[ContactSheetEntry],
    dest: &Path,
    sheet: &ContactSheetOptions,
    output: &ExportOptions,
    overwrite: bool,
) -> Result<ContactSheetResult, DecodeError> {
    if entries.is_empty() {
        return Err(DecodeError::InvalidPath(
            "Contact sheet needs at least one photo".to_owned(),
        ));
    }
    if entries.len() > MAX_CONTACT_SHEET_ITEMS {
        return Err(DecodeError::InvalidPath(format!(
            "Contact sheet supports at most {MAX_CONTACT_SHEET_ITEMS} photos (got {})",
            entries.len()
        )));
    }
    if !format_matches_extension(output.format, dest) {
        return Err(DecodeError::InvalidPath(format!(
            "Contact sheet destination '{}' must use the .{} extension",
            dest.display(),
            output.format.extension()
        )));
    }
    for e in entries {
        guard_not_source(&e.path, dest)?;
    }
    if !overwrite && (dest.exists() || dest.symlink_metadata().is_ok()) {
        return Err(DecodeError::DestinationExists(dest.to_path_buf()));
    }
    let sheet = sheet.validated()?;
    let lay = layout(entries.len(), &sheet)?;

    let cell_opts = ExportOptions {
        scale: OutputScale::LongEdge {
            pixels: sheet.cell_px,
        },
        allow_upscale: true,
        color_space: output.color_space,
        output_sharpen: 0.0,
        watermark: TextWatermark::default(),
        respect_crop: true,
        ..ExportOptions::default()
    };
    let rendered: Vec<CellRender> = entries
        .par_iter()
        .map(|e| {
            let img = crate::load_file_proxy(&e.path, Some(sheet.cell_px.max(256)))
                .map_err(|err| err.to_string())?;
            render_developed_srgb_f32(&img, &e.recipe, &cell_opts).map_err(|err| err.to_string())
        })
        .collect();

    let bg = [0.11_f32, 0.11, 0.115];
    let frame = [0.16_f32, 0.16, 0.165];
    let fg = [0.86_f32, 0.86, 0.87];
    let mut canvas = vec![bg; lay.width * lay.height];
    let mut failed = Vec::new();
    let mut ok = 0usize;

    if lay.title_h > 0 {
        let scale = (lay.title_h / 12).max(2);
        draw_text(
            &mut canvas,
            lay.width,
            lay.margin,
            lay.margin + (lay.title_h - 7 * scale) / 2,
            lay.width - 2 * lay.margin,
            scale,
            &sheet.title,
            fg,
        );
    }

    for (i, (entry, res)) in entries.iter().zip(rendered).enumerate() {
        let col = i % lay.cols;
        let row = i / lay.cols;
        let cx = lay.margin + col * (lay.cell + lay.gap);
        let cy = lay.margin + lay.title_h + row * (lay.cell + lay.caption_h + lay.gap);
        for y in cy..cy + lay.cell {
            canvas[y * lay.width + cx..y * lay.width + cx + lay.cell].fill(frame);
        }
        match res {
            Ok((w, h, buf)) => {
                let (w, h) = ((w as usize).min(lay.cell), (h as usize).min(lay.cell));
                let ox = cx + (lay.cell - w) / 2;
                let oy = cy + (lay.cell - h) / 2;
                let src_w = buf.len() / h.max(1);
                for y in 0..h {
                    let dst = (oy + y) * lay.width + ox;
                    canvas[dst..dst + w].copy_from_slice(&buf[y * src_w..y * src_w + w]);
                }
                ok += 1;
            }
            Err(err) => failed.push((entry.path.clone(), err)),
        }
        if lay.caption_h > 0 {
            let scale = (lay.caption_h / 10).max(1);
            draw_text(
                &mut canvas,
                lay.width,
                cx,
                cy + lay.cell + (lay.caption_h - 7 * scale) / 2,
                lay.cell,
                scale,
                &caption_for(entry, sheet.caption),
                fg,
            );
        }
    }

    write_encoded_rgb_atomic(dest, lay.width as u32, lay.height as u32, &canvas, output)?;
    Ok(ContactSheetResult {
        path: dest.to_path_buf(),
        width: lay.width as u32,
        height: lay.height as u32,
        rendered: ok,
        failed,
    })
}

static SHEET_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Encodes an already-developed `[0, 1]` RGB buffer in `options.format`, embeds the ICC profile,
/// and writes it atomically (temp dotfile + `sync_all` + `rename`).
pub(crate) fn write_encoded_rgb_atomic(
    dest: &Path,
    w: u32,
    h: u32,
    px: &[[f32; 3]],
    options: &ExportOptions,
) -> Result<(), DecodeError> {
    let to_u8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    let to_u16 = |v: f32| (v * 65535.0).round().clamp(0.0, 65535.0) as u16;
    let img_err = |source| DecodeError::Image {
        path: dest.to_path_buf(),
        source,
    };
    let mut sink = std::io::Cursor::new(Vec::<u8>::new());
    match options.format {
        ExportFormat::Jpeg { quality } => {
            let rgb8: Vec<u8> = px.iter().flat_map(|p| p.map(to_u8)).collect();
            JpegEncoder::new_with_quality(&mut sink, quality.clamp(1, 100))
                .encode(&rgb8, w, h, ExtendedColorType::Rgb8)
                .map_err(img_err)?;
        }
        ExportFormat::WebP => {
            let rgb8: Vec<u8> = px.iter().flat_map(|p| p.map(to_u8)).collect();
            WebPEncoder::new_lossless(&mut sink)
                .encode(&rgb8, w, h, ExtendedColorType::Rgb8)
                .map_err(img_err)?;
        }
        ExportFormat::Png8 => {
            let rgb8: Vec<u8> = px.iter().flat_map(|p| p.map(to_u8)).collect();
            ImageBuffer::<Rgb<u8>, _>::from_raw(w, h, rgb8)
                .ok_or_else(|| DecodeError::InvalidBuffer("contact sheet buffer".to_owned()))?
                .write_to(&mut sink, ImageFormat::Png)
                .map_err(img_err)?;
        }
        ExportFormat::Png16 | ExportFormat::Tiff16 => {
            let rgb16: Vec<u16> = px.iter().flat_map(|p| p.map(to_u16)).collect();
            let fmt = if options.format == ExportFormat::Tiff16 {
                ImageFormat::Tiff
            } else {
                ImageFormat::Png
            };
            ImageBuffer::<Rgb<u16>, _>::from_raw(w, h, rgb16)
                .ok_or_else(|| DecodeError::InvalidBuffer("contact sheet buffer".to_owned()))?
                .write_to(&mut sink, fmt)
                .map_err(img_err)?;
        }
        ExportFormat::Psd8 | ExportFormat::Psd16 => {
            let psd = if options.format == ExportFormat::Psd8 {
                let rgb8: Vec<u8> = px.iter().flat_map(|p| p.map(to_u8)).collect();
                crate::psd::encode_psd8(w, h, &rgb8)
            } else {
                let rgb16: Vec<u16> = px.iter().flat_map(|p| p.map(to_u16)).collect();
                crate::psd::encode_psd16(w, h, &rgb16)
            }
            .map_err(|e| DecodeError::InvalidBuffer(format!("{e} ({})", dest.display())))?;
            sink.get_mut().extend_from_slice(&psd);
        }
    }
    let bytes = crate::export_output::finish_encoded(sink.into_inner(), options, dest)?;

    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source| DecodeError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    let fname = dest
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "contact_sheet".to_owned());
    let seq = SHEET_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{fname}.tmp.{}.{seq}", std::process::id()));
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |source| DecodeError::Io { path, source }
    };
    let write = (|| -> Result<(), DecodeError> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(io_err(&tmp))?;
        f.write_all(&bytes).map_err(io_err(&tmp))?;
        f.sync_all().map_err(io_err(&tmp))?;
        Ok(())
    })();
    if let Err(e) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, dest).map_err(|source| {
        let _ = std::fs::remove_file(&tmp);
        DecodeError::Io {
            path: dest.to_path_buf(),
            source,
        }
    })?;
    #[cfg(unix)]
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_output::test_support::temp_dir;

    fn write_photo(dir: &Path, name: &str, rgb: [u8; 3]) -> PathBuf {
        let p = dir.join(name);
        image::RgbImage::from_pixel(64, 48, image::Rgb(rgb))
            .save(&p)
            .unwrap();
        p
    }

    #[test]
    fn contact_sheet_renders_labelled_grid_with_icc() {
        let dir = temp_dir("sheet");
        let entries: Vec<ContactSheetEntry> = (0..5)
            .map(|i| ContactSheetEntry {
                path: write_photo(&dir, &format!("p{i}.png"), [40 * i as u8 + 30, 90, 160]),
                recipe: DevelopRecipe::default(),
                rating: i as u8,
            })
            .collect();
        let dest = dir.join("sheet.png");
        let sheet = ContactSheetOptions {
            columns: 3,
            cell_px: 96,
            caption: SheetCaption::FilenameRating,
            title: "Shoot 42".to_owned(),
        };
        let output = ExportOptions {
            format: ExportFormat::Png8,
            ..ExportOptions::default()
        };
        let res = export_contact_sheet(&entries, &dest, &sheet, &output, false).unwrap();
        assert_eq!(res.rendered, 5);
        assert!(res.failed.is_empty());
        // 3 columns × 2 rows: margin 12, gap 6, caption 14, title 24.
        assert_eq!(
            (res.width, res.height),
            (12 * 2 + 3 * 96 + 2 * 6, 12 * 2 + 24 + 2 * (96 + 14) + 6)
        );
        let img = image::open(&dest).unwrap().to_rgb8();
        assert_eq!((img.width(), img.height()), (res.width, res.height));
        // Cell centers carry photo content (blue-dominant), not the background.
        let c = img.get_pixel(12 + 48, 12 + 24 + 48);
        assert!(c[2] > c[0] && c[2] > 100, "{c:?}");
        // Caption pixels exist (bright text) under the first cell.
        let caption_row = 12 + 24 + 96;
        let bright = (caption_row..caption_row + 14)
            .flat_map(|y| (12..12 + 96).map(move |x| (x, y)))
            .filter(|&(x, y)| img.get_pixel(x, y)[0] > 200)
            .count();
        assert!(bright > 20, "caption glyphs drawn ({bright})");
        assert!(crate::icc_embed::png_extract_icc(&std::fs::read(&dest).unwrap()).is_some());

        // overwrite=false refuses, source paths and wrong extensions are rejected.
        assert!(matches!(
            export_contact_sheet(&entries, &dest, &sheet, &output, false),
            Err(DecodeError::DestinationExists(_))
        ));
        assert!(export_contact_sheet(&entries, &entries[0].path, &sheet, &output, true).is_err());
        assert!(
            export_contact_sheet(&entries, &dir.join("s.jpg"), &sheet, &output, false).is_err()
        );
        assert!(export_contact_sheet(&[], &dir.join("e.png"), &sheet, &output, false).is_err());
        let bad_cols = ContactSheetOptions {
            columns: 0,
            ..sheet.clone()
        };
        assert!(
            export_contact_sheet(&entries, &dir.join("c.png"), &bad_cols, &output, false).is_err()
        );

        // A missing photo is reported, not fatal.
        let mut with_missing = entries.clone();
        with_missing.push(ContactSheetEntry {
            path: dir.join("missing.png"),
            recipe: DevelopRecipe::default(),
            rating: 0,
        });
        let res2 = export_contact_sheet(
            &with_missing,
            &dir.join("m.jpg"),
            &sheet,
            &ExportOptions::default(),
            false,
        )
        .unwrap();
        assert_eq!((res2.rendered, res2.failed.len()), (5, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
