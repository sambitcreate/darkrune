//! Keeps the app cheap: reused frames must look like freshly drawn ones, and nothing may wake the
//! window once it is at rest.

use std::time::Duration;

use darkrune_core::{AdjustmentLayer, BrushDab, LayerMaskItem, MaskShape, SCALAR_PARAMS};
use rune::compose::{CacheTrim, Compositor, Frame};
use rune::render::Renderer;
use rune::{Env, Runtime};

use crate::compositor::DarkroomCompositor;
use crate::state::AppState;
use crate::workspace_state::Jiggle;

const SIZE: (u32, u32) = (1100, 720);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// A window without a window: one renderer and target that any compositor can draw into.
struct Rig {
    device: wgpu::Device,
    queue: wgpu::Queue,
    ui: Renderer,
    target: wgpu::Texture,
    rt: Runtime<AppState>,
    now: f64,
}

fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let mut fut = std::pin::pin!(fut);
    loop {
        if let std::task::Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

impl Rig {
    /// `None` on machines without a GPU, where these tests have nothing to check.
    fn new() -> Option<Self> {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .ok()?;
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        let ui = Renderer::new(&device, FORMAT);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("power test target"),
            size: wgpu::Extent3d {
                width: SIZE.0,
                height: SIZE.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let mut rt = Runtime::new(
            AppState::default(),
            crate::view,
            (SIZE.0 as f32, SIZE.1 as f32),
            Env::new(true, 1.0),
        );
        rt.track_marks = true;
        Some(Self {
            device,
            queue,
            ui,
            target,
            rt,
            now: 0.0,
        })
    }

    /// Runs the UI until its own transitions finish.
    fn settle_ui(&mut self) {
        for _ in 0..600 {
            self.rt.frame(self.now);
            self.now += 1.0 / 60.0;
            if !self.rt.animating {
                return;
            }
        }
        panic!("the UI never stopped animating");
    }

    fn draw(&mut self, comp: &mut DarkroomCompositor) {
        self.ui
            .upload_images(&self.device, &self.queue, &mut self.rt.images);
        let view = self.target.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        comp.render(&mut Frame {
            device: &self.device,
            queue: &self.queue,
            encoder: &mut encoder,
            target: &view,
            format: FORMAT,
            size: SIZE,
            dt: 1.0 / 60.0,
            update_ms: 0.0,
            rt: &mut self.rt,
            ui: &mut self.ui,
        });
        self.ui.submit(&self.queue, encoder);
    }

    fn pixels(&mut self, comp: &mut DarkroomCompositor) -> Vec<u8> {
        self.draw(comp);
        let stride = (SIZE.0 * 4).next_multiple_of(256);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(stride * SIZE.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: SIZE.0,
                height: SIZE.1,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("readback");
        slice.get_mapped_range().expect("mapped").to_vec()
    }

    /// Draws until the light rig rests, failing if it never does.
    fn settle_light(&mut self, comp: &mut DarkroomCompositor) {
        for _ in 0..90 {
            self.draw(comp);
            if !comp.animating() {
                return;
            }
        }
        panic!("the light rig never settled");
    }
}

type Edit = (&'static str, fn(&mut AppState));

fn mask_layer(s: &mut AppState) -> &mut AdjustmentLayer {
    s.recipe.layers.last_mut().expect("the masked layer")
}

/// One change per input the reused picture depends on. The masked layer keeps the same number of
/// masks throughout, which the old light-emission key could not tell apart.
const EDITS: &[Edit] = &[
    ("exposure", |s| s.recipe.exposure = 0.8),
    ("curve", |s| {
        s.recipe.curves.rgb = vec![[0.0, 0.0], [0.5, 0.72], [1.0, 1.0]];
    }),
    ("camera profile", |s| {
        s.recipe.camera_profile = "vivid_velvia".to_owned();
    }),
    ("masked layer", |s| {
        let mut layer = AdjustmentLayer::new("mask", "Mask");
        layer.adjustments.exposure = 2.0;
        layer
            .masks
            .push(LayerMaskItem::new(MaskShape::BrushStrokes {
                strokes: vec![BrushDab {
                    x: 0.25,
                    y: 0.25,
                    radius: 0.2,
                    ..BrushDab::default()
                }],
            }));
        s.recipe.layers.push(layer);
    }),
    ("mask moved", |s| {
        if let MaskShape::BrushStrokes { strokes } = &mut mask_layer(s).masks[0].shape {
            strokes[0].x = 0.75;
        }
    }),
    ("mask feather", |s| mask_layer(s).masks[0].feather = 0.05),
    ("mask inverted", |s| mask_layer(s).masks[0].inverted = true),
    ("creative layers", |s| {
        let look = darkrune_core::resolve_look("cinestill_800t_halation", None).unwrap();
        darkrune_core::apply_look_with_seed(
            &mut s.recipe,
            &look,
            1.0,
            Some("power"),
            true,
            darkrune_core::SeedOverride::UsePolicy,
        )
        .unwrap();
    }),
    ("creative layer opacity", |s| {
        s.recipe.creative_layers[0].opacity *= 0.4;
    }),
    ("split compare", |s| s.camera.split_compare = true),
    ("split position", |s| s.camera.split_pos = 0.2),
    ("zoom", |s| {
        s.camera.split_compare = false;
        s.camera.zoom = 2.0;
    }),
    ("light theme", |s| {
        s.appearance.theme_mode = crate::ui::ThemeMode::Light;
    }),
    ("lighting off", |s| {
        s.appearance.ambient_lighting = crate::ui::AmbientLightingMode::Off;
    }),
    ("grade without lighting", |s| s.recipe.exposure = -0.6),
    ("settings", |s| s.show_settings = true),
    ("back to the photo", |s| s.show_settings = false),
];

fn apply(rig: &mut Rig, edit: fn(&mut AppState)) {
    edit(&mut rig.rt.state);
    rig.rt.state.recompute_histogram();
    rig.rt.state.bump_all_ui_revs();
    rig.rt.invalidate();
    rig.settle_ui();
}

/// Bytes that differ by more than `tolerance`.
fn differing(a: &[u8], b: &[u8], tolerance: u8) -> usize {
    a.iter()
        .zip(b)
        .filter(|(x, y)| x.abs_diff(**y) > tolerance)
        .count()
}

#[test]
fn reused_frames_match_a_cold_render_after_every_kind_of_change() {
    let Some(mut rig) = Rig::new() else { return };
    let mut warm = DarkroomCompositor::default();
    rig.settle_ui();
    let mut before = rig.pixels(&mut warm);
    for &(name, edit) in EDITS {
        apply(&mut rig, edit);
        rig.settle_light(&mut warm);
        // Views without a photograph draw changed frames with Rune's own partial-redraw path, which
        // rounds some blends one step (1/255) differently from the pass that fills the cache.
        let tolerance = u8::from(rig.rt.state.show_settings);
        // Whatever the last settling frame did, these cover filling the cache and reusing it.
        let shown: Vec<_> = (0..3).map(|_| rig.pixels(&mut warm)).collect();
        let cold = rig.pixels(&mut DarkroomCompositor::default());
        assert!(cold != before, "{name}: the edit should be visible");
        for (i, frame) in shown.iter().enumerate() {
            let n = differing(frame, &cold, tolerance);
            assert_eq!(
                n, 0,
                "{name}: repeat {i} differs from a cold render in {n} bytes"
            );
        }
        before = cold;
    }
}

#[test]
fn repeated_frames_are_reused_and_survive_a_trim() {
    let Some(mut rig) = Rig::new() else { return };
    let mut comp = DarkroomCompositor::default();
    rig.settle_ui();
    rig.settle_light(&mut comp);
    let first = rig.pixels(&mut comp);
    rig.draw(&mut comp);
    let drawn = comp.stats();
    for _ in 0..10 {
        rig.draw(&mut comp);
    }
    let after = comp.stats();
    assert_eq!(after.frames, drawn.frames + 10);
    assert_eq!((after.lit, after.photo), (drawn.lit, drawn.photo));

    assert!(comp.trim_caches(CacheTrim::Rest { all: false }));
    assert!(rig.pixels(&mut comp) == first, "after a trim at rest");
    assert!(rig.pixels(&mut comp) == first, "refilled");
    assert!(comp.trim_caches(CacheTrim::Rest { all: true }));
    assert!(!comp.trim_caches(CacheTrim::Rest { all: true }));
    assert!(rig.pixels(&mut comp) == first, "after an unseen trim");
}

#[test]
fn every_scalar_parameter_reaches_the_reuse_key() {
    let Some(mut rig) = Rig::new() else { return };
    let mut warm = DarkroomCompositor::default();
    rig.settle_ui();
    let mut visible = 0;
    for spec in SCALAR_PARAMS {
        let neutral = rig.rt.state.recipe.clone();
        rig.settle_light(&mut warm);
        rig.draw(&mut warm);
        rig.draw(&mut warm);
        let before = rig.pixels(&mut warm);
        let old = (spec.get)(&neutral);
        let new = if (spec.max - old).abs() > (old - spec.min).abs() {
            spec.max
        } else {
            spec.min
        };
        // Only the recipe changes, so a stale key would show the old picture.
        (spec.set)(&mut rig.rt.state.recipe, new);
        rig.rt.state.compiled_recipe =
            darkrune_core::CompiledRecipe::from_recipe(&rig.rt.state.recipe);
        rig.settle_light(&mut warm);
        let shown = rig.pixels(&mut warm);
        let cold = rig.pixels(&mut DarkroomCompositor::default());
        let n = differing(&shown, &cold, 0);
        assert_eq!(n, 0, "{}: stale picture ({n} bytes differ)", spec.id);
        visible += usize::from(shown != before);
        rig.rt.state.recipe = neutral;
        rig.rt.state.compiled_recipe =
            darkrune_core::CompiledRecipe::from_recipe(&rig.rt.state.recipe);
    }
    // A few only act together with another setting (a profile's strength, vignette shape).
    assert!(
        visible * 3 > SCALAR_PARAMS.len() * 2,
        "only {visible} of {} parameters changed the picture",
        SCALAR_PARAMS.len()
    );
}

/// Long enough apart that a wake is an event (a toast closing), not a loop.
const RARE_WAKE_SECS: f64 = 0.25;

#[test]
fn no_scene_wakes_the_window_once_at_rest() {
    let mut busy = Vec::new();
    for &(name, scene) in crate::SCENES {
        let mut state = AppState {
            ephemeral_scene: true,
            ..AppState::default()
        };
        scene(&mut state);
        let mut rt = Runtime::new(state, crate::view, (1360.0, 860.0), Env::new(true, 1.0));
        rt.poll = Some(crate::poll_app);
        let mut now = 0.0;
        // Edit Mode's jiggle is the longest motion: under three seconds.
        for _ in 0..240 {
            rt.frame(now);
            now += 1.0 / 60.0;
        }
        let wake_in = |rt: &Runtime<AppState>| rt.wake_deadline().map(|at| at - rt.clock);
        // A timer that happens to be due (the next slide) is fine if the one after it is far off.
        if wake_in(&rt).is_some_and(|d| d < RARE_WAKE_SECS) {
            now += RARE_WAKE_SECS;
            rt.frame(now);
            rt.frame(now + 1.0 / 60.0);
        }
        let next = wake_in(&rt);
        if rt.animating || next.is_some_and(|d| d < RARE_WAKE_SECS) {
            busy.push(format!(
                "{name} (animating {}, wake {next:?})",
                rt.animating
            ));
        }
    }
    assert!(busy.is_empty(), "still busy after 4 s: {busy:#?}");
}

#[test]
fn jiggle_settles_and_stops_waking() {
    let mut j = Jiggle::default();
    assert_eq!(j.step(1.0, true), (false, None), "nothing kicked it");

    j.kick();
    let mut t = 1.0;
    let mut frames = 0;
    let mut widest = 0.0_f32;
    loop {
        let (moved, next) = j.step(t, true);
        assert!(moved);
        widest = widest.max(j.pose(7, 1.0, 0.0, 0.0).angle_rad.abs());
        let Some(wait) = next else { break };
        assert!(wait >= Duration::from_millis(16), "no faster than 60 Hz");
        t += wait.as_secs_f64();
        frames += 1;
        assert!(frames < 240, "the burst must end");
    }
    assert!(widest > 0.9_f32.to_radians(), "full strength on the way");
    assert_eq!(j.pose(7, 1.0, 1.0, 1.0), Default::default());
    assert_eq!(j.step(t + 1.0, true), (false, None));

    // Losing focus stops it with one last frame, and only a new kick brings it back.
    j.kick();
    assert!(j.step(t + 2.0, true).1.is_some());
    assert_eq!(j.step(t + 2.1, false), (true, None));
    assert_eq!(j.step(t + 2.2, true), (false, None));

    j.reduced_motion = true;
    j.kick();
    assert_eq!(j.step(t + 3.0, true), (false, None), "Reduce Motion");
}

#[test]
fn dock_icon_retries_are_spaced_out_and_give_up() {
    use crate::app_icon::DockIconRetry;
    let start = std::time::Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);

    // Asked on every 4 ms frame, it still tries only when due, then stops for good.
    let (mut retry, mut tries) = (DockIconRetry::default(), Vec::new());
    for ms in (0..20_000).step_by(4) {
        let mut tried = false;
        let wait = retry.attempt(at(ms), || {
            tried = true;
            false
        });
        if tried {
            tries.push(ms);
        }
        assert_eq!(wait.is_some(), tries.len() < 8, "at {ms} ms");
    }
    assert_eq!(tries.len(), 8);
    assert_eq!(tries[..3], [0, 40, 120]);
    assert!((4_000..6_000).contains(&tries[7]), "{tries:?}");

    // One that works later on is applied once and leaves nothing pending.
    let mut retry = DockIconRetry::default();
    assert_eq!(
        retry.attempt(at(0), || false),
        Some(Duration::from_millis(40))
    );
    assert_eq!(
        retry.attempt(at(30), || panic!("early")),
        Some(Duration::from_millis(10))
    );
    assert_eq!(retry.attempt(at(40), || true), None);
}
