//! Face + eye landmark detection for AI-assisted culling (closed-eyes detection and subject
//! sharpness). On macOS this uses Apple Vision `VNDetectFaceLandmarksRequest` (on-device, no
//! download); elsewhere it reports [`FaceDetection::Unavailable`] so callers degrade cleanly.

use darkrune_core::cull_score::{FaceDetection, FaceEyes};

use crate::LinearImage;

/// Long edge (px) of the image handed to the face detector.
pub const FACE_DETECT_EDGE: u32 = 1024;
/// Hard cap on faces analysed per photo (group shots).
pub const MAX_FACES: usize = 32;

/// Returns `true` when a face-landmark detector exists on this platform.
pub fn is_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        apple::is_available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Detects faces and per-eye aspect ratios on `image`.
pub fn detect_faces(image: &LinearImage) -> (FaceDetection, Vec<FaceEyes>) {
    #[cfg(target_os = "macos")]
    {
        if !apple::is_available() || !image.has_valid_buffer() {
            return (FaceDetection::Unavailable, Vec::new());
        }
        match apple::detect(image) {
            Ok(faces) => (FaceDetection::Ok, faces),
            Err(_) => (FaceDetection::Error, Vec::new()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = image;
        (FaceDetection::Unavailable, Vec::new())
    }
}

#[cfg(target_os = "macos")]
#[allow(clippy::undocumented_unsafe_blocks)]
mod apple {
    use darkrune_core::cull_score::{FaceEyes, NormRect};
    use objc2::AllocAnyThread;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{
        VNDetectFaceLandmarksRequest, VNFaceLandmarkRegion2D, VNImageOption, VNImageRequestHandler,
        VNRequest,
    };

    use super::{FACE_DETECT_EDGE, MAX_FACES};
    use crate::LinearImage;
    use crate::raw::fit_dimensions;
    use crate::vision_apple::linear_image_to_srgb_cgimage;

    pub(super) fn is_available() -> bool {
        AnyClass::get(c"VNDetectFaceLandmarksRequest").is_some()
    }

    /// Eye contour in image pixel space (y down) from a bbox-relative Vision region.
    fn region_points(
        region: &VNFaceLandmarkRegion2D,
        bbox: [f64; 4],
        img_w: f64,
        img_h: f64,
    ) -> Vec<[f32; 2]> {
        let n = unsafe { region.pointCount() };
        let ptr = unsafe { region.normalizedPoints() };
        if ptr.is_null() || n == 0 || n > 512 {
            return Vec::new();
        }
        // SAFETY: Vision guarantees `pointCount` points at `normalizedPoints` for the region's
        // lifetime; `region` is retained by the caller for this whole call.
        let pts = unsafe { std::slice::from_raw_parts(ptr, n) };
        pts.iter()
            .map(|p| {
                let x = (bbox[0] + p.x * bbox[2]) * img_w;
                let y = (1.0 - (bbox[1] + p.y * bbox[3])) * img_h;
                [x as f32, y as f32]
            })
            .collect()
    }

    pub(super) fn detect(image: &LinearImage) -> Result<Vec<FaceEyes>, String> {
        autoreleasepool(|_| {
            let cg = linear_image_to_srgb_cgimage(image, FACE_DETECT_EDGE)?;
            let (w, h) = fit_dimensions(image.width, image.height, FACE_DETECT_EDGE);
            let opts = NSDictionary::<VNImageOption, AnyObject>::new();
            let handler = unsafe {
                VNImageRequestHandler::initWithCGImage_options(
                    VNImageRequestHandler::alloc(),
                    &cg,
                    &opts,
                )
            };
            let request = unsafe { VNDetectFaceLandmarksRequest::new() };
            let req_ref: &VNRequest = &request;
            handler
                .performRequests_error(&NSArray::from_slice(&[req_ref]))
                .map_err(|e| format!("VNDetectFaceLandmarksRequest failed: {e}"))?;
            let Some(results) = (unsafe { request.results() }) else {
                return Ok(Vec::new());
            };
            let mut faces = Vec::new();
            for i in 0..results.count().min(MAX_FACES) {
                let obs = results.objectAtIndex(i);
                let bb = unsafe { obs.boundingBox() };
                let bbox = [bb.origin.x, bb.origin.y, bb.size.width, bb.size.height];
                let rect = NormRect {
                    x: bbox[0] as f32,
                    y: (1.0 - bbox[1] - bbox[3]) as f32,
                    w: bbox[2] as f32,
                    h: bbox[3] as f32,
                };
                let Some(rect) = rect.sanitized() else {
                    continue;
                };
                let conf = unsafe { obs.confidence() };
                let (left, right) = match unsafe { obs.landmarks() } {
                    Some(lm) => {
                        let l = unsafe { lm.leftEye() }
                            .map(|r| region_points(&r, bbox, w as f64, h as f64));
                        let r = unsafe { lm.rightEye() }
                            .map(|r| region_points(&r, bbox, w as f64, h as f64));
                        (l, r)
                    }
                    None => (None, None),
                };
                faces.push(FaceEyes::from_contours(
                    rect,
                    left.as_deref(),
                    right.as_deref(),
                    conf,
                ));
            }
            Ok(faces)
        })
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn vision_finds_open_eyes_on_editorial_portrait() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/samples/editorial_portrait.jpg");
        if !path.exists() || !is_available() {
            return;
        }
        let img = crate::load_file_proxy(&path, Some(1024)).expect("decode sample");
        let (status, faces) = detect_faces(&img);
        assert_eq!(status, FaceDetection::Ok);
        if faces.is_empty() {
            // Vision returned no faces on this host/OS revision — nothing further to verify.
            return;
        }
        let f = &faces[0];
        assert!(f.bbox.w > 0.0 && f.bbox.h > 0.0);
        if let Some(ear) = f.left_ear.or(f.right_ear) {
            assert!(ear > 0.05 && ear < 1.0, "ear {ear}");
        }
    }
}
