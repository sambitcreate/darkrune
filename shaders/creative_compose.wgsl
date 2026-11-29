// Pass 3 — Creative Stack Compositor & Viewer Stage.
// Reads cached scene-referred HDR linear texture (output of Pass 1 or Pass 2 optics),
// applies filmic tonemap, evaluates ordered PostTonemapDisplay creative layers bit-for-bit
// matching `crates/core/src/creative_math.rs`, and applies all viewer-only overlays
// (mask overlay, soft-proof, clipping warnings, focus mask, split-compare, crop/grid, loupe).

struct DevelopUniforms {
    slot_rect: vec4<f32>,
    dims: vec4<f32>,
    camera: vec4<f32>,
    tone_a: vec4<f32>,
    tone_b: vec4<f32>,
    color_fx: vec4<f32>,
    flags: vec4<f32>,
    shadows_wheel: vec4<f32>,
    midtones_wheel: vec4<f32>,
    highlights_wheel: vec4<f32>,
    hsl: array<vec4<f32>, 8>,
    detail: vec4<f32>,
    atmosphere: vec4<f32>,
    levels: vec4<f32>,
    bw_channels: array<vec4<f32>, 2>,
    geo_crop: vec4<f32>,
    geo_xform: vec4<f32>,
    overlay_flags: vec4<f32>,
    master_wheel: vec4<f32>,
    bw_split: vec4<f32>,
    levels_r_in: vec4<f32>,
    levels_g_in: vec4<f32>,
    levels_b_in: vec4<f32>,
    levels_rgb_out: vec4<f32>,
    levels_b_out_curve: vec4<f32>,
    detail_ext: vec4<f32>,
    style_modes: vec4<f32>,
    advanced_color: array<vec4<f32>, 12>,
    skin_tone: array<vec4<f32>, 3>,
    lens: vec4<f32>,
    geo_keystone: vec4<f32>,
    viewport_extra: vec4<f32>,
    loupe_params: vec4<f32>,
    mask_overlay: vec4<f32>,
    layer_meta: array<vec4<f32>, 16>,
    layer_adj: array<vec4<f32>, 48>,
    layer_luma_a: array<vec4<f32>, 16>,
    layer_luma_b: array<vec4<f32>, 16>,
    heal_spots: array<vec4<f32>, 32>,
    film_neg_a: vec4<f32>,
    film_neg_b: vec4<f32>,
    profile_params: vec4<f32>,
    detail_nr: vec4<f32>,
    optics_ext: vec4<f32>,
    recon_ext: vec4<f32>,
    soft_proof: vec4<f32>,
}

struct CreativeLayerGpu {
    // [kind_code, blend_mode, seed_u32, flags]
    // kind_code:
    //   10 = TonalHeadroom
    //   11 = BaseSubstrate
    //   12 = TextureStack
    //   13 = AnalogGrain
    //   14 = DustAndScratches
    //   15 = LightLeak
    //   16 = FilmLut
    //   17 = GradientMap
    //   18 = Halftone
    //   19 = BorderFrame
    // flags:
    //   bit 0: mask_inverted
    //   bit 1: has_any_mask
    //   bit 2: has_spatial_mask
    //   bit 5: has_blend_if
    //   bit 6: aux_bool (orthogonal_weave)
    //   bit 7: has_lut_3d (FilmLut)
    header: vec4<u32>,
    // [mask_tile_idx, _unused, aux_u32_a, aux_u32_b]
    extra: vec4<u32>,
    // [opacity, fill_opacity, 0.0, 0.0]
    weights: vec4<f32>,
    // BlendIfRange: [black_lo, black_hi, white_lo, white_hi]
    blend_if: vec4<f32>,
    // Ordered mask chain (up to 4 items): each u32 packs kind (0..2) | (op << 2) | (inverted << 4)
    mask_ops: vec4<u32>,
    // Per-item LumaRange parameters: [low, high, low_falloff, high_falloff]
    luma_masks: array<vec4<f32>, 4>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    p2: vec4<f32>,
    p3: vec4<f32>,
}

struct CreativeTexPassGpu {
    // [offset_x, offset_y, scale, angle_rad]
    xf_a: vec4<f32>,
    // [rot_90, flip_x, flip_y, spec_flip_x]
    xf_b: vec4<u32>,
    // [spec_flip_y, tex_slot (0xFFFFFFFF=none), blend_mode, invert]
    pass_meta: vec4<u32>,
    // [opacity, fill_opacity, contrast, exposure_bias]
    params: vec4<f32>,
}

struct CreativeStackBuffer {
    // [post_layer_count, hdr_w, hdr_h, lut_slot_count]
    header: vec4<u32>,
    layers: array<CreativeLayerGpu, 12>,
    tex_passes: array<CreativeTexPassGpu, 48>,
    grad_stops: array<vec4<f32>, 96>,
}

@group(0) @binding(0)
var<uniform> u: DevelopUniforms;

@group(0) @binding(1)
var photo_tex: texture_2d<f32>;

@group(0) @binding(2)
var linear_sampler: sampler;

@group(0) @binding(3)
var repeat_sampler: sampler;

@group(0) @binding(4)
var hdr_tex: texture_2d<f32>;

@group(0) @binding(5)
var creative_tex_array: texture_2d_array<f32>;

@group(0) @binding(6)
var creative_mask_atlas: texture_2d_array<f32>;

@group(0) @binding(7)
var creative_lut_3d: texture_3d<f32>;

@group(0) @binding(8)
var adj_mask_atlas: texture_2d<f32>;

@group(0) @binding(9)
var<storage, read> creative: CreativeStackBuffer;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) slot_uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
    );
    let uv = corners[vid];
    let px = u.slot_rect.xy + uv * u.slot_rect.zw;
    let ndc = vec2<f32>(
        (px.x / max(u.dims.x, 1.0)) * 2.0 - 1.0,
        1.0 - (px.y / max(u.dims.y, 1.0)) * 2.0,
    );
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.slot_uv = uv;
    return out;
}

// ── Bit-Exact Integer PRNG (Zero float sin/fract hashes) ────────────────────

fn pcg_hash_u32(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let shift = (state >> 28u) + 4u;
    let word = ((state >> shift) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rotl32(v: u32, n: u32) -> u32 {
    return (v << n) | (v >> (32u - n));
}

fn hash_u32_2d(x: u32, y: u32, seed: u32) -> u32 {
    let hx = pcg_hash_u32(x + seed * 0x9E3779B9u);
    let hy = pcg_hash_u32(y + (hx ^ 0x85EBCA6Bu));
    return pcg_hash_u32(hx ^ rotl32(hy, 13u) ^ seed);
}

fn hash_u32_to_f32(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

fn value_noise_2d_u32(x: f32, y: f32, seed: u32) -> f32 {
    let xi = i32(floor(x));
    let yi = i32(floor(y));
    let tx = x - f32(xi);
    let ty = y - f32(yi);
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);

    let v00 = hash_u32_to_f32(hash_u32_2d(bitcast<u32>(xi), bitcast<u32>(yi), seed));
    let v10 = hash_u32_to_f32(hash_u32_2d(bitcast<u32>(xi + 1), bitcast<u32>(yi), seed));
    let v01 = hash_u32_to_f32(hash_u32_2d(bitcast<u32>(xi), bitcast<u32>(yi + 1), seed));
    let v11 = hash_u32_to_f32(hash_u32_2d(bitcast<u32>(xi + 1), bitcast<u32>(yi + 1), seed));
    let a = v00 + (v10 - v00) * sx;
    let b = v01 + (v11 - v01) * sx;
    return a + (b - a) * sy;
}

// ── Color Space, Filmic Tonemap & Luminance Helpers ─────────────────────────

fn luma709(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn luma709_display(rgb: vec3<f32>) -> f32 {
    return clamp(dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
}

fn linear_to_srgb_channel(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    if c <= 0.0031308 {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        linear_to_srgb_channel(rgb.r),
        linear_to_srgb_channel(rgb.g),
        linear_to_srgb_channel(rgb.b),
    );
}

fn srgb_to_linear_channel(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear_channel(rgb.r),
        srgb_to_linear_channel(rgb.g),
        srgb_to_linear_channel(rgb.b),
    );
}

fn filmic_channel(x: f32) -> f32 {
    let v = max(x, 0.0);
    if v <= 0.75 {
        return v;
    }
    let over = v - 0.75;
    return 0.75 + (over / (1.0 + over * 4.0));
}

fn filmic_channel_curve(x: f32, curve_mode: u32) -> f32 {
    let v = max(x, 0.0);
    if curve_mode == 1u {
        let lifted = v * (1.0 + 0.55 / (1.0 + v * 7.0));
        if lifted <= 0.70 {
            return lifted;
        }
        let over = lifted - 0.70;
        return 0.70 + (over / (1.0 + over * (1.0 / 0.30)));
    } else if curve_mode == 2u {
        if v <= 0.0 {
            return 0.0;
        }
        let c = 0.18 * pow(v / 0.18, 1.22);
        if c <= 0.72 {
            return c;
        }
        let over = c - 0.72;
        return 0.72 + (over / (1.0 + over * (1.0 / 0.28)));
    } else if curve_mode == 3u {
        return clamp(v, 0.0, 1.0);
    }
    return filmic_channel(v);
}

fn filmic_tonemap(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        filmic_channel(rgb.r),
        filmic_channel(rgb.g),
        filmic_channel(rgb.b),
    );
}

fn filmic_tonemap_curve(rgb: vec3<f32>, curve_mode: u32) -> vec3<f32> {
    return vec3<f32>(
        filmic_channel_curve(rgb.r, curve_mode),
        filmic_channel_curve(rgb.g, curve_mode),
        filmic_channel_curve(rgb.b, curve_mode),
    );
}

// ── 3D LUT Shaper (Matches ProfileLut3D::sample_trilinear) ──────────────────

const LUT_SHAPER_MAX_LINEAR: f32 = 64.0;
const LUT_SHAPER_KNEE: f32 = 0.005;
const LUT_SHAPER_LOG_DENOM: f32 = 13.643969;

fn lut_shaper_forward(x: f32) -> f32 {
    let v = max(x, 0.0);
    return clamp(log2(1.0 + v / LUT_SHAPER_KNEE) / LUT_SHAPER_LOG_DENOM, 0.0, 1.0);
}

fn lut_shaper_inverse(s: f32) -> f32 {
    let sc = clamp(s, 0.0, 1.0);
    return max(LUT_SHAPER_KNEE * (exp2(sc * LUT_SHAPER_LOG_DENOM) - 1.0), 0.0);
}

fn apply_creative_lut_3d(rgb_lin: vec3<f32>, slot: u32, total_slots: u32) -> vec3<f32> {
    let c = max(rgb_lin, vec3<f32>(0.0));
    let s = vec3<f32>(
        lut_shaper_forward(c.r),
        lut_shaper_forward(c.g),
        lut_shaper_forward(c.b),
    );
    let uv_x = (0.5 + s.r * 32.0) / 33.0;
    let uv_y = (0.5 + s.g * 32.0) / 33.0;
    let depth = f32(max(total_slots, 1u) * 33u);
    let uv_z = (f32(slot * 33u) + 0.5 + s.b * 32.0) / depth;
    let sampled = textureSampleLevel(creative_lut_3d, linear_sampler, vec3<f32>(uv_x, uv_y, uv_z), 0.0).rgb;
    let hdr_excess = max(c - vec3<f32>(LUT_SHAPER_MAX_LINEAR), vec3<f32>(0.0));
    return max(
        vec3<f32>(
            lut_shaper_inverse(sampled.r),
            lut_shaper_inverse(sampled.g),
            lut_shaper_inverse(sampled.b),
        ) + hdr_excess,
        vec3<f32>(0.0),
    );
}

// ── Exact 17 Blend Modes + All 8 Adobe Special-8 Fill Opacity Modes + Blend-If ─

fn is_special_eight(mode: u32) -> bool {
    return (mode >= 6u && mode <= 10u) || (mode >= 14u && mode <= 16u);
}

fn blend_channel_standard(b: f32, s: f32, mode: u32) -> f32 {
    if mode == 0u {
        return s;
    } else if mode == 1u {
        return b * s;
    } else if mode == 2u {
        return 1.0 - (1.0 - b) * (1.0 - s);
    } else if mode == 3u {
        return select(1.0 - 2.0 * (1.0 - b) * (1.0 - s), 2.0 * b * s, b < 0.5);
    } else if mode == 4u {
        if s <= 0.5 {
            return b - (1.0 - 2.0 * s) * b * (1.0 - b);
        }
        let d = select(sqrt(max(b, 0.0)), ((16.0 * b - 12.0) * b + 4.0) * b, b <= 0.25);
        return b + (2.0 * s - 1.0) * (d - b);
    } else if mode == 5u {
        return select(1.0 - 2.0 * (1.0 - b) * (1.0 - s), 2.0 * b * s, s < 0.5);
    } else if mode == 11u {
        return b + s - 2.0 * b * s;
    }
    return s;
}

fn blend_channel_special_eight(b: f32, s: f32, mode: u32, fill_opacity: f32) -> f32 {
    let f = clamp(fill_opacity, 0.0, 1.0);
    if mode == 6u {
        // LinearDodge
        return clamp(b + f * s, 0.0, 1.0);
    } else if mode == 7u {
        // ColorDodge
        if b <= 0.0 {
            return 0.0;
        }
        let denom = max(1.0 - f * s, 1e-5);
        return min(b / denom, 1.0);
    } else if mode == 8u {
        // ColorBurn
        if b >= 1.0 {
            return 1.0;
        }
        let denom = max(1.0 - f * (1.0 - s), 1e-5);
        return clamp(1.0 - (1.0 - b) / denom, 0.0, 1.0);
    } else if mode == 9u {
        // LinearBurn
        return clamp(b + f * (s - 1.0), 0.0, 1.0);
    } else if mode == 10u {
        // Difference
        return clamp(abs(b - f * s), 0.0, 1.0);
    } else if mode == 14u {
        // VividLight
        if s <= 0.5 {
            if b >= 1.0 {
                return 1.0;
            }
            let denom = max(1.0 - f * (1.0 - 2.0 * s), 1e-5);
            return clamp(1.0 - (1.0 - b) / denom, 0.0, 1.0);
        }
        if b <= 0.0 {
            return 0.0;
        }
        let denom = max(1.0 - f * (2.0 * s - 1.0), 1e-5);
        return clamp(b / denom, 0.0, 1.0);
    } else if mode == 15u {
        // LinearLight
        return clamp(b + f * (2.0 * s - 1.0), 0.0, 1.0);
    } else if mode == 16u {
        // HardMix
        if f >= 1.0 - 1e-5 {
            return select(0.0, 1.0, b + s >= 1.0);
        }
        return clamp((b + f * s - f) / max(1.0 - f, 1e-5), 0.0, 1.0);
    }
    return blend_channel_standard(b, s, mode);
}

fn set_lum_pdf(rgb: vec3<f32>, target_l: f32) -> vec3<f32> {
    let cur_l = 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
    let d = target_l - cur_l;
    var c = rgb + vec3<f32>(d);
    let l = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    if n < 0.0 {
        let denom = max(l - n, 1e-5);
        c = vec3<f32>(l) + ((c - vec3<f32>(l)) * l) / denom;
    }
    if x > 1.0 {
        let denom = max(x - l, 1e-5);
        c = vec3<f32>(l) + ((c - vec3<f32>(l)) * (1.0 - l)) / denom;
    }
    return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn blend_rgb(base: vec3<f32>, src: vec3<f32>, mode: u32, opacity: f32, fill_opacity: f32) -> vec3<f32> {
    let op = clamp(opacity, 0.0, 1.0);
    let fill = clamp(fill_opacity, 0.0, 1.0);
    if op <= 1e-6 || fill <= 1e-6 {
        return base;
    }
    let b = clamp(base, vec3<f32>(0.0), vec3<f32>(1.0));
    let s = clamp(src, vec3<f32>(0.0), vec3<f32>(1.0));

    if is_special_eight(mode) {
        let blended = vec3<f32>(
            blend_channel_special_eight(b.r, s.r, mode, fill),
            blend_channel_special_eight(b.g, s.g, mode, fill),
            blend_channel_special_eight(b.b, s.b, mode, fill),
        );
        return b + (blended - b) * op;
    }

    let alpha = op * fill;
    var blended: vec3<f32>;
    if mode == 12u {
        blended = set_lum_pdf(s, luma709_display(b));
    } else if mode == 13u {
        blended = set_lum_pdf(b, luma709_display(s));
    } else {
        blended = vec3<f32>(
            blend_channel_standard(b.r, s.r, mode),
            blend_channel_standard(b.g, s.g, mode),
            blend_channel_standard(b.b, s.b, mode),
        );
    }
    return clamp(b + (blended - b) * alpha, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn eval_blend_if(has_blend_if: bool, r: vec4<f32>, underlying_luma: f32) -> f32 {
    if !has_blend_if {
        return 1.0;
    }
    let y = clamp(underlying_luma, 0.0, 1.0);
    let lo_span = r.y - r.x;
    let lo_factor = select(
        clamp((y - r.x) / max(lo_span, 1e-5), 0.0, 1.0),
        select(0.0, 1.0, y >= r.x),
        r.y <= r.x + 1e-6,
    );
    let hi_span = r.w - r.z;
    let hi_factor = select(
        clamp((r.w - y) / max(hi_span, 1e-5), 0.0, 1.0),
        select(0.0, 1.0, y <= r.w),
        r.w <= r.z + 1e-6,
    );
    return clamp(lo_factor * hi_factor, 0.0, 1.0);
}

// ── Mask Helpers (Creative & Adjustment Overlays) ───────────────────────────

fn smoothstep_safe(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if abs(span) <= 1e-6 {
        return select(0.0, 1.0, x >= edge1);
    }
    let t = clamp((x - edge0) / span, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn luma_range_mask(luma_tone: f32, low: f32, high: f32, low_falloff: f32, high_falloff: f32) -> f32 {
    let y = clamp(luma_tone, 0.0, 1.0);
    let lo = clamp(low, 0.0, 1.0);
    let hi = clamp(high, lo, 1.0);
    let lf = clamp(low_falloff, 0.0, 1.0);
    let hf = clamp(high_falloff, 0.0, 1.0);

    var lo_w = select(0.0, 1.0, y >= lo);
    if lf > 1e-5 {
        lo_w = smoothstep_safe(lo - lf, lo, y);
    }
    var hi_w = select(0.0, 1.0, y <= hi);
    if hf > 1e-5 {
        hi_w = 1.0 - smoothstep_safe(hi, hi + hf, y);
    }
    return clamp(lo_w * hi_w, 0.0, 1.0);
}

fn combine_mask_op(base_m: f32, next_m: f32, op_code: u32) -> f32 {
    if op_code == 1u {
        return clamp(base_m - next_m, 0.0, 1.0);
    } else if op_code == 2u {
        return clamp(base_m * next_m, 0.0, 1.0);
    }
    return max(base_m, next_m);
}

fn sample_mask_tile(atlas: texture_2d<f32>, tile_idx: u32, uv: vec2<f32>) -> f32 {
    let col = f32(tile_idx % 4u);
    let row = f32(tile_idx / 4u);
    let local_u = (0.5 + clamp(uv.x, 0.0, 1.0) * 511.0) / 512.0;
    let local_v = (0.5 + clamp(uv.y, 0.0, 1.0) * 511.0) / 512.0;
    let atlas_uv = vec2<f32>((col + local_u) * 0.25, (row + local_v) * 0.25);
    return textureSampleLevel(atlas, linear_sampler, atlas_uv, 0.0).r;
}

fn sample_creative_mask_tile(tile_idx: u32, uv: vec2<f32>) -> vec4<f32> {
    let local_u = (0.5 + clamp(uv.x, 0.0, 1.0) * 511.0) / 512.0;
    let local_v = (0.5 + clamp(uv.y, 0.0, 1.0) * 511.0) / 512.0;
    return textureSampleLevel(
        creative_mask_atlas,
        linear_sampler,
        vec2<f32>(local_u, local_v),
        i32(tile_idx),
        0.0,
    );
}

fn eval_creative_layer_mask(layer: CreativeLayerGpu, uv: vec2<f32>, luma_tone: f32) -> f32 {
    let flags = layer.header.w;
    let mask_inv = (flags & 1u) != 0u;
    let has_any = (flags & 2u) != 0u;
    if !has_any {
        return select(1.0, 0.0, mask_inv);
    }
    let has_spatial = (flags & 4u) != 0u;
    var spatial_vals = vec4<f32>(0.0);
    if has_spatial {
        spatial_vals = sample_creative_mask_tile(layer.extra.x, uv);
    }

    var m = 0.0;
    var initialized = false;
    for (var k: u32 = 0u; k < 4u; k = k + 1u) {
        let item_meta = layer.mask_ops[k];
        let kind = item_meta & 3u;
        if kind == 0u {
            continue;
        }
        let op_code = (item_meta >> 2u) & 3u;
        let item_inv = (item_meta & 16u) != 0u;
        var val = 0.0;
        if kind == 1u {
            val = spatial_vals[k];
        } else {
            let lm = layer.luma_masks[k];
            val = luma_range_mask(luma_tone, lm.x, lm.y, lm.z, lm.w);
            if item_inv {
                val = 1.0 - val;
            }
        }
        if !initialized {
            m = val;
            initialized = true;
        } else {
            m = combine_mask_op(m, val, op_code);
        }
    }

    var out_m = select(1.0, m, initialized);
    if mask_inv {
        out_m = 1.0 - out_m;
    }
    return clamp(out_m, 0.0, 1.0);
}

fn eval_adj_layer_mask_raw(layer_idx: u32, img_uv: vec2<f32>, luma_tone: f32) -> f32 {
    let lmeta = u.layer_meta[layer_idx];
    let has_spatial = lmeta.w > 0.5;
    var m = 0.0;
    if has_spatial {
        m = sample_mask_tile(adj_mask_atlas, layer_idx, img_uv);
    }
    let lb = u.layer_luma_b[layer_idx];
    if lb.x > 0.5 {
        let la = u.layer_luma_a[layer_idx];
        var lm = luma_range_mask(luma_tone, la.x, la.y, la.z, la.w);
        if lb.z > 0.5 {
            lm = 1.0 - lm;
        }
        let op = u32(round(lb.y));
        if has_spatial {
            m = combine_mask_op(m, lm, op);
        } else if op == 1u {
            m = clamp(1.0 - lm, 0.0, 1.0);
        } else {
            m = lm;
        }
    }
    if lmeta.z > 0.5 {
        m = 1.0 - m;
    }
    return clamp(m, 0.0, 1.0);
}

// ── Texture Pass UV Transform & Procedural Generators ───────────────────────

fn short_edge_coords(uv: vec2<f32>, w: f32, h: f32) -> vec2<f32> {
    let sw = max(w, 1.0);
    let sh = max(h, 1.0);
    let short_e = min(sw, sh);
    return vec2<f32>(uv.x * (sw / short_e), uv.y * (sh / short_e));
}

fn transform_pass_uv(uv: vec2<f32>, w: f32, h: f32, pass_data: CreativeTexPassGpu) -> vec2<f32> {
    let sw = max(w, 1.0);
    let sh = max(h, 1.0);
    let short_e = min(sw, sh);
    var p = vec2<f32>(
        (uv.x - 0.5) * (sw / short_e) * pass_data.xf_a.z,
        (uv.y - 0.5) * (sh / short_e) * pass_data.xf_a.z,
    );
    if abs(pass_data.xf_a.w) > 1e-5 {
        let sa = sin(pass_data.xf_a.w);
        let ca = cos(pass_data.xf_a.w);
        p = vec2<f32>(p.x * ca - p.y * sa, p.x * sa + p.y * ca);
    }
    let rot = pass_data.xf_b.x & 3u;
    if rot == 1u {
        p = vec2<f32>(-p.y, p.x);
    } else if rot == 2u {
        p = vec2<f32>(-p.x, -p.y);
    } else if rot == 3u {
        p = vec2<f32>(p.y, -p.x);
    }
    if pass_data.xf_b.y != 0u {
        p.x = -p.x;
    }
    if pass_data.xf_b.z != 0u {
        p.y = -p.y;
    }
    var out_uv = vec2<f32>(p.x + 0.5 + pass_data.xf_a.x, p.y + 0.5 + pass_data.xf_a.y);
    if pass_data.xf_b.w != 0u {
        out_uv.x = 1.0 - out_uv.x;
    }
    if pass_data.pass_meta.x != 0u {
        out_uv.y = 1.0 - out_uv.y;
    }
    return out_uv;
}

fn sample_creative_tile(slot: u32, suv: vec2<f32>) -> f32 {
    let uv_wrap = suv - floor(suv);
    return textureSampleLevel(creative_tex_array, repeat_sampler, uv_wrap, i32(slot), 0.0).r;
}

fn adjust_texture_sample(raw: f32, contrast: f32, exposure_bias: f32, invert: bool) -> f32 {
    var v = select(raw, 1.0 - raw, invert);
    if abs(contrast) > 1e-5 {
        let factor = select(1.0 / max(1.0 - contrast * 2.0, 1e-5), 1.0 + contrast * 2.0, contrast >= 0.0);
        v = clamp((v - 0.5) * factor + 0.5, 0.0, 1.0);
    }
    return clamp(v + exposure_bias, 0.0, 1.0);
}

fn eval_procedural_grain(uv: vec2<f32>, w: f32, h: f32, size: f32, roughness: f32, color_chroma: f32, seed: u32) -> vec3<f32> {
    let p = short_edge_coords(uv, w, h);
    let freq = 720.0 - clamp(size, 0.0, 1.0) * 540.0;
    let rough = clamp(roughness, 0.0, 1.0);
    let chroma = clamp(color_chroma, 0.0, 1.0);

    let g_coarse = value_noise_2d_u32(p.x * freq, p.y * freq, seed) - 0.5;
    let g_fine = value_noise_2d_u32(p.x * freq * 2.03, p.y * freq * 2.03, seed + 17u) - 0.5;
    let luma_grain = g_coarse * (0.65 - 0.25 * rough) + g_fine * (0.35 + 0.35 * rough);

    if chroma <= 1e-4 {
        let v = clamp(0.5 + luma_grain, 0.0, 1.0);
        return vec3<f32>(v, v, v);
    }

    let cr = value_noise_2d_u32(p.x * freq * 0.85, p.y * freq * 0.85, seed + 101u) - 0.5;
    let cg = value_noise_2d_u32(p.x * freq * 0.85, p.y * freq * 0.85, seed + 211u) - 0.5;
    let cb = value_noise_2d_u32(p.x * freq * 0.85, p.y * freq * 0.85, seed + 307u) - 0.5;
    return clamp(
        vec3<f32>(
            0.5 + luma_grain + cr * chroma * 0.55,
            0.5 + luma_grain + cg * chroma * 0.55,
            0.5 + luma_grain + cb * chroma * 0.55,
        ),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
}

fn eval_procedural_dust_scratches(
    uv: vec2<f32>,
    w: f32,
    h: f32,
    dust_density: f32,
    hair_density: f32,
    scratch_density: f32,
    size: f32,
    seed: u32,
) -> f32 {
    let p = short_edge_coords(uv, w, h);
    let sz = clamp(size, 0.1, 2.0);
    var acc = 0.0;

    if dust_density > 1e-4 {
        let grid = 24.0;
        let gx = i32(floor(p.x * grid));
        let gy = i32(floor(p.y * grid));
        let fx = p.x * grid - f32(gx);
        let fy = p.y * grid - f32(gy);
        let h0 = hash_u32_2d(bitcast<u32>(gx), bitcast<u32>(gy), seed);
        if hash_u32_to_f32(h0) < dust_density * 0.38 {
            let h1 = pcg_hash_u32(h0 ^ 0x13579BDFu);
            let h2 = pcg_hash_u32(h1 ^ 0x2468ACE0u);
            let cx = 0.15 + 0.70 * hash_u32_to_f32(h1);
            let cy = 0.15 + 0.70 * hash_u32_to_f32(h2);
            let rad = max((0.025 + 0.055 * hash_u32_to_f32(pcg_hash_u32(h2))) * sz, 1e-5);
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = sqrt(dx * dx + dy * dy);
            if dist < rad {
                let fall = 1.0 - dist / rad;
                acc = max(acc, fall * fall);
            }
        }
    }

    if hair_density > 1e-4 {
        let grid = 8.0;
        let gx = i32(floor(p.x * grid));
        let gy = i32(floor(p.y * grid));
        let fx = p.x * grid - f32(gx);
        let fy = p.y * grid - f32(gy);
        let h0 = hash_u32_2d(bitcast<u32>(gx), bitcast<u32>(gy), seed + 701u);
        if hash_u32_to_f32(h0) < hair_density * 0.25 {
            let h1 = pcg_hash_u32(h0 ^ 0x9E3779B9u);
            let h2 = pcg_hash_u32(h1 ^ 0x85EBCA6Bu);
            let h3 = pcg_hash_u32(h2 ^ 0xC2B2AE35u);
            let ax = 0.1 + 0.8 * hash_u32_to_f32(h1);
            let ay = 0.1 + 0.8 * hash_u32_to_f32(h2);
            let ang = hash_u32_to_f32(h3) * 6.28318530718;
            let len = (0.18 + 0.30 * hash_u32_to_f32(pcg_hash_u32(h3))) * min(sz, 1.4);
            let bx = ax + cos(ang) * len;
            let by = ay + sin(ang) * len;
            let vx = bx - ax;
            let vy = by - ay;
            let denom = max(vx * vx + vy * vy, 1e-6);
            let t = clamp(((fx - ax) * vx + (fy - ay) * vy) / denom, 0.0, 1.0);
            let bend = (t * (1.0 - t)) * 0.16 * (hash_u32_to_f32(h0 ^ h3) - 0.5);
            let px_c = ax + vx * t - vy * bend;
            let py_c = ay + vy * t + vx * bend;
            let dx = fx - px_c;
            let dy = fy - py_c;
            let dist = sqrt(dx * dx + dy * dy);
            let thickness = max(0.012 * sz, 1e-5);
            if dist < thickness {
                let taper = clamp(t * (1.0 - t) * 4.0, 0.0, 1.0);
                acc = max(acc, (1.0 - dist / thickness) * taper * 0.85);
            }
        }
    }

    if scratch_density > 1e-4 {
        let cols = 48.0;
        let col = i32(floor(p.x * cols));
        let fx = p.x * cols - f32(col);
        let h0 = pcg_hash_u32(bitcast<u32>(col) ^ (seed * 31u + 1337u));
        if hash_u32_to_f32(h0) < scratch_density * 0.22 {
            let cx = 0.2 + 0.6 * hash_u32_to_f32(pcg_hash_u32(h0));
            let wobble = (value_noise_2d_u32(f32(col), p.y * 6.0, seed + 99u) - 0.5) * 0.12;
            let dist = abs(fx - (cx + wobble));
            let width_px = max(0.055 * sz, 1e-5);
            if dist < width_px {
                let seg_mask = value_noise_2d_u32(f32(col) * 3.1, p.y * 3.5, seed + 409u);
                if seg_mask > 0.35 {
                    let s_val = (1.0 - dist / width_px) * ((seg_mask - 0.35) / 0.65);
                    acc = max(acc, s_val * 0.78);
                }
            }
        }
    }

    return clamp(acc, 0.0, 1.0);
}

fn eval_procedural_light_leak(
    uv: vec2<f32>,
    style: u32,
    position: vec2<f32>,
    angle_rad: f32,
    spread: f32,
    color_a: vec3<f32>,
    color_b: vec3<f32>,
    seed: u32,
) -> vec3<f32> {
    let sp = clamp(spread, 0.05, 1.5);
    let sa = sin(angle_rad);
    let ca = cos(angle_rad);
    let dx = uv.x - position.x;
    let dy = uv.y - position.y;
    let rx = dx * ca - dy * sa;
    let ry = dx * sa + dy * ca;
    let organic = value_noise_2d_u32(uv.x * 3.2, uv.y * 3.2, seed) * 0.25 + 0.875;

    var intensity = 0.0;
    var grad_t = 0.0;
    if style == 0u {
        // CornerGlow
        let dist = sqrt(rx * rx + (ry * 0.75) * (ry * 0.75));
        let g = exp(-(dist * dist) / max(sp * sp * 0.42, 1e-4));
        intensity = g * organic;
        grad_t = clamp(dist / max(sp, 0.1), 0.0, 1.0);
    } else if style == 1u {
        // EdgeStreak
        let band = exp(-(rx * rx) / max(sp * sp * 0.14, 1e-4));
        let along = exp(-(ry * ry) / max(sp * sp * 1.4, 1e-4));
        intensity = band * (0.35 + 0.65 * along) * organic;
        grad_t = clamp((ry + 0.5) * 0.5, 0.0, 1.0);
    } else if style == 2u {
        // DualEdge
        let left = exp(-(uv.x * uv.x) / max(sp * sp * 0.16, 1e-4));
        let right = exp(-((1.0 - uv.x) * (1.0 - uv.x)) / max(sp * sp * 0.12, 1e-4));
        intensity = min(left + 0.7 * right, 1.0) * organic;
        grad_t = clamp(uv.x, 0.0, 1.0);
    } else {
        // BurnStrip (3u)
        let strip = exp(-(rx * rx) / max(sp * sp * 0.06, 1e-4));
        let flicker = value_noise_2d_u32(uv.x * 9.0, uv.y * 2.5, seed + 59u);
        intensity = strip * (0.5 + 0.5 * flicker);
        grad_t = clamp(abs(rx) / max(sp * 0.4, 0.05), 0.0, 1.0);
    }

    let t = clamp(grad_t, 0.0, 1.0);
    return clamp(mix(color_a, color_b, t) * intensity, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn eval_gradient_stops(layer_idx: u32, stop_count: u32, t: f32) -> vec3<f32> {
    if stop_count == 0u {
        return vec3<f32>(t, t, t);
    }
    let base = layer_idx * 8u;
    let first = creative.grad_stops[base];
    if t <= first.x || stop_count == 1u {
        return first.yzw;
    }
    let last = creative.grad_stops[base + stop_count - 1u];
    if t >= last.x {
        return last.yzw;
    }
    for (var k: u32 = 0u; k < 7u; k = k + 1u) {
        if k + 1u >= stop_count {
            break;
        }
        let a = creative.grad_stops[base + k];
        let b = creative.grad_stops[base + k + 1u];
        if t >= a.x && t <= b.x {
            let span = max(b.x - a.x, 1e-5);
            let f = clamp((t - a.x) / span, 0.0, 1.0);
            return mix(a.yzw, b.yzw, f);
        }
    }
    return last.yzw;
}

fn eval_procedural_halftone(
    uv: vec2<f32>,
    w: f32,
    h: f32,
    pattern: u32,
    frequency: f32,
    angle_rad: f32,
    contrast: f32,
    dot_gain: f32,
    luma: f32,
) -> f32 {
    let p = short_edge_coords(uv, w, h);
    let sa = sin(angle_rad);
    let ca = cos(angle_rad);
    let rx = (p.x * ca - p.y * sa) * frequency;
    let ry = (p.x * sa + p.y * ca) * frequency;

    var screen = 0.0;
    if pattern == 0u {
        let fx = rx - floor(rx) - 0.5;
        let fy = ry - floor(ry) - 0.5;
        let r = sqrt(fx * fx + fy * fy) * 1.41421356237;
        screen = clamp(1.0 - r, 0.0, 1.0);
    } else if pattern == 1u {
        let fy = abs(ry - floor(ry) - 0.5) * 2.0;
        screen = clamp(1.0 - fy, 0.0, 1.0);
    } else {
        let a = abs(rx - floor(rx) - 0.5) * 2.0;
        let b = abs(ry - floor(ry) - 0.5) * 2.0;
        screen = clamp(1.0 - min(a, b), 0.0, 1.0);
    }

    let tgt_luma = clamp(luma - dot_gain * 0.35, 0.0, 1.0);
    let softness = max(0.35 - clamp(contrast, 0.0, 1.0) * 0.31, 0.02);
    let edge0 = clamp(screen - softness, 0.0, 1.0);
    let edge1 = clamp(screen + softness, edge0 + 1e-4, 1.0);
    let t = clamp((tgt_luma - edge0) / max(edge1 - edge0, 1e-5), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn eval_procedural_border(
    uv: vec2<f32>,
    w: f32,
    h: f32,
    style: u32,
    border_width: f32,
    aspect_inner: f32,
    roughness: f32,
    corner_radius: f32,
    inner_shadow: f32,
    seed: u32,
) -> vec2<f32> {
    let bw = clamp(border_width, 0.005, 0.25);
    let sw = max(w, 1.0);
    let sh = max(h, 1.0);
    let short_e = min(sw, sh);
    let span_x = sw / short_e;
    let span_y = sh / short_e;
    let px = uv.x * span_x;
    let py = uv.y * span_y;

    var left = bw;
    var right = bw;
    var top = bw;
    var bottom = bw;
    if style == 2u {
        // Polaroid
        bottom = min(bw * 3.1, span_y * 0.32);
    } else if style == 1u {
        // FilmRebate
        left = bw * 0.85;
        right = bw * 0.85;
        top = bw * 1.45;
        bottom = bw * 1.45;
    }

    if aspect_inner > 0.1 {
        let inner_w = max(span_x - left - right, 0.1);
        let inner_h = max(span_y - top - bottom, 0.1);
        let cur_inner_aspect = inner_w / inner_h;
        if cur_inner_aspect > aspect_inner {
            let target_w = inner_h * aspect_inner;
            let extra = (inner_w - target_w) * 0.5;
            left += extra;
            right += extra;
        } else {
            let target_h = inner_w / max(aspect_inner, 1e-5);
            let extra = (inner_h - target_h) * 0.5;
            top += extra;
            bottom += extra;
        }
    }

    var rough_amp = roughness * 0.002;
    if style == 3u {
        rough_amp = roughness * 0.016;
    } else if style == 1u {
        rough_amp = roughness * 0.004;
    }

    var edge_jitter = 0.0;
    if rough_amp > 1e-5 {
        let p = vec2<f32>(px - 0.5 * span_x, py - 0.5 * span_y);
        let n1 = value_noise_2d_u32(p.x * 36.0, p.y * 36.0, seed) - 0.5;
        let n2 = value_noise_2d_u32(p.x * 96.0, p.y * 96.0, seed + 47u) - 0.5;
        edge_jitter = (0.7 * n1 + 0.3 * n2) * rough_amp;
    }

    let cx = 0.5 * (left + (span_x - right));
    let cy = 0.5 * (top + (span_y - bottom));
    let hx = max(0.5 * (span_x - left - right), 0.05);
    let hy = max(0.5 * (span_y - top - bottom), 0.05);
    let r = clamp(corner_radius, 0.0, min(hx, hy) * 0.5);

    let qx = abs(px - cx) - (hx - r);
    let qy = abs(py - cy) - (hy - r);
    let ox = max(qx, 0.0);
    let oy = max(qy, 0.0);
    let outside = sqrt(ox * ox + oy * oy);
    let inside = min(max(qx, qy), 0.0);
    let sd = outside + inside - r + edge_jitter;

    let aa = max(1.2 / short_e, 0.0012);
    var border_cov = clamp((sd + aa * 0.5) / aa, 0.0, 1.0);

    if style == 1u && border_cov > 0.5 {
        let in_top_band = py > top * 0.22 && py < top * 0.78;
        let in_bot_band = py > span_y - bottom * 0.78 && py < span_y - bottom * 0.22;
        if in_top_band || in_bot_band {
            let phase = fract(px * 10.0);
            if phase > 0.22 && phase < 0.78 {
                border_cov = 0.82;
            }
        }
    }

    var shadow_mul = 1.0;
    if inner_shadow > 1e-4 && sd < 0.0 {
        let dist_in = -sd;
        let band = 0.018;
        let t = clamp(dist_in / band, 0.0, 1.0);
        shadow_mul = 1.0 - inner_shadow * 0.35 * (1.0 - t) * (1.0 - t);
    }

    return vec2<f32>(border_cov, shadow_mul);
}

// ── Ordered Post-Tonemap Creative Stack Evaluation ──────────────────────────

fn evaluate_creative_post_stack(
    start_srgb: vec3<f32>,
    uv: vec2<f32>,
    eval_w: f32,
    eval_h: f32,
    in_crop: bool,
) -> vec3<f32> {
    let layer_count = min(creative.header.x, 12u);
    if layer_count == 0u {
        return start_srgb;
    }
    let wf = max(eval_w, 1.0);
    let hf = max(eval_h, 1.0);
    let lut_slot_count = max(creative.header.w, 1u);
    let px_x = u32(clamp(floor(uv.x * wf), 0.0, max(wf - 1.0, 0.0)));
    let px_y = u32(clamp(floor(uv.y * hf), 0.0, max(hf - 1.0, 0.0)));

    var cur = clamp(start_srgb, vec3<f32>(0.0), vec3<f32>(1.0));

    for (var li: u32 = 0u; li < 12u; li = li + 1u) {
        if li >= layer_count {
            break;
        }
        let layer = creative.layers[li];
        let kind = layer.header.x;
        let blend_mode = layer.header.y;
        let layer_seed = layer.header.z;
        let flags = layer.header.w;
        let layer_op = clamp(layer.weights.x, 0.0, 1.0);
        let layer_fill = clamp(layer.weights.y, 0.0, 1.0);
        if layer_op <= 1e-5 || layer_fill <= 1e-5 {
            continue;
        }

        let base = cur;
        let luma = luma709_display(base);
        let has_blend_if = (flags & 32u) != 0u;
        let mask = eval_creative_layer_mask(layer, uv, luma) * eval_blend_if(has_blend_if, layer.blend_if, luma);
        if mask <= 1e-5 {
            continue;
        }

        if kind == 10u {
            // TonalHeadroom
            let shadow_lift = layer.p0.x;
            let shadow_lo = layer.p0.y;
            let shadow_hi = layer.p0.z;
            let highlight_pull = layer.p0.w;
            let highlight_lo = layer.p1.x;
            let highlight_hi = layer.p1.y;
            let s_span = max(shadow_hi - shadow_lo, 1e-4);
            let h_span = max(highlight_hi - highlight_lo, 1e-4);
            if shadow_lift > 1e-5 {
                let sw = (1.0 - clamp((luma - shadow_lo) / s_span, 0.0, 1.0)) * shadow_lift * layer_op * mask;
                if sw > 1e-5 {
                    cur = blend_rgb(cur, vec3<f32>(0.42), 2u, sw, 1.0);
                }
            }
            if highlight_pull > 1e-5 {
                let hw = clamp((luma - highlight_lo) / h_span, 0.0, 1.0) * highlight_pull * layer_op * mask;
                if hw > 1e-5 {
                    cur = blend_rgb(cur, vec3<f32>(0.68), 9u, hw, 1.0);
                }
            }
        } else if kind == 11u {
            // BaseSubstrate
            let pass_base = li * 4u;
            let grain_op = layer.p0.x;
            let halftone_op = layer.p0.y;
            let paper_op = layer.p0.z;
            let p_mean = layer.p0.w;
            let ortho = (flags & 64u) != 0u;

            let p_g = creative.tex_passes[pass_base];
            if grain_op > 1e-4 && p_g.pass_meta.y != 0xFFFFFFFFu {
                let suv = transform_pass_uv(uv, wf, hf, p_g);
                let g = sample_creative_tile(p_g.pass_meta.y, suv);
                cur = blend_rgb(cur, vec3<f32>(g), 4u, grain_op * layer_op * mask, layer_fill);
            }
            let p_h = creative.tex_passes[pass_base + 1u];
            if halftone_op > 1e-4 && p_h.pass_meta.y != 0xFFFFFFFFu {
                let suv = transform_pass_uv(uv, wf, hf, p_h);
                let ht = sample_creative_tile(p_h.pass_meta.y, suv);
                cur = blend_rgb(cur, vec3<f32>(ht), 4u, halftone_op * layer_op * mask, layer_fill);
            }
            let p_pa = creative.tex_passes[pass_base + 2u];
            if paper_op > 1e-4 && p_pa.pass_meta.y != 0xFFFFFFFFu {
                let suv_a = transform_pass_uv(uv, wf, hf, p_pa);
                var p = sample_creative_tile(p_pa.pass_meta.y, suv_a);
                if ortho {
                    let p_pb = creative.tex_passes[pass_base + 3u];
                    if p_pb.pass_meta.y != 0xFFFFFFFFu {
                        let suv_b = transform_pass_uv(uv, wf, hf, p_pb);
                        let pb = sample_creative_tile(p_pb.pass_meta.y, suv_b);
                        p = 0.5 * (p + pb);
                    }
                }
                let centered = clamp(0.5 + (p - p_mean), 0.0, 1.0);
                cur = blend_rgb(cur, vec3<f32>(centered), 4u, paper_op * layer_op * mask, layer_fill);
            }
        } else if kind == 12u {
            // TextureStack
            let pass_base = li * 4u;
            let pass_count = min(layer.extra.z, 4u);
            let tint = layer.p0.xyz;
            let ts = clamp(layer.p0.w, 0.0, 1.0);
            let tint_mul = vec3<f32>(1.0 - ts) + tint * ts;
            for (var pi: u32 = 0u; pi < 4u; pi = pi + 1u) {
                if pi >= pass_count {
                    break;
                }
                let sp = creative.tex_passes[pass_base + pi];
                if sp.pass_meta.y == 0xFFFFFFFFu {
                    continue;
                }
                let suv = transform_pass_uv(uv, wf, hf, sp);
                let raw = sample_creative_tile(sp.pass_meta.y, suv);
                let val = adjust_texture_sample(raw, sp.params.z, sp.params.w, sp.pass_meta.w != 0u);
                let tinted = vec3<f32>(val) * tint_mul;
                cur = blend_rgb(cur, tinted, sp.pass_meta.z, sp.params.x * layer_op * mask, sp.params.y);
            }
        } else if kind == 13u {
            // AnalogGrain
            let amount = layer.p0.x;
            if amount > 1e-5 {
                let sz = layer.p0.y;
                let rough = layer.p0.z;
                let chroma = layer.p0.w;
                let sh_weight = layer.p1.x;
                let hi_rolloff = layer.p1.y;
                let sh_boost = 1.0 + sh_weight * (1.0 - luma) * (1.0 - luma) * 0.7;
                let hi_atten = 1.0 - hi_rolloff * (luma * luma) * 0.65;
                let env = clamp(sh_boost * hi_atten, 0.1, 1.5);
                let g = eval_procedural_grain(uv, wf, hf, sz, rough, chroma, layer_seed);
                let eff_op = clamp(amount * env * layer_op * mask, 0.0, 1.0);
                cur = blend_rgb(base, g, blend_mode, eff_op, layer_fill);
            }
        } else if kind == 14u {
            // DustAndScratches
            let raw = eval_procedural_dust_scratches(
                uv,
                wf,
                hf,
                layer.p0.x,
                layer.p0.y,
                layer.p0.z,
                layer.p1.x,
                layer_seed,
            );
            if raw > 1e-4 {
                let shaped = pow(max(raw, 0.0), 1.4 - clamp(layer.p1.y, 0.0, 1.0) * 0.8);
                let val = clamp(shaped * layer.p0.w, 0.0, 1.0);
                cur = blend_rgb(base, vec3<f32>(val), blend_mode, layer_op * mask, layer_fill);
            }
        } else if kind == 15u {
            // LightLeak
            let amount = layer.p0.x;
            if amount > 1e-5 {
                let leak = eval_procedural_light_leak(
                    uv,
                    layer.extra.z,
                    layer.p0.yz,
                    layer.p0.w,
                    layer.p1.x,
                    layer.p1.yzw,
                    layer.p2.xyz,
                    layer_seed,
                );
                let scaled = clamp(leak * amount, vec3<f32>(0.0), vec3<f32>(1.0));
                cur = blend_rgb(base, scaled, blend_mode, layer_op * mask, layer_fill);
            }
        } else if kind == 16u {
            // FilmLut
            let strength = layer.p0.x;
            if strength > 1e-5 {
                let toe = clamp(layer.p0.y, 0.0, 0.25);
                let white_cap = clamp(layer.p0.z, 0.75, 1.0);
                let dither_amp = clamp(layer.p0.w, 0.0, 0.03);
                var graded = base;
                if (flags & 128u) != 0u {
                    let lin = srgb_to_linear(base);
                    let lut_lin = apply_creative_lut_3d(lin, layer.extra.z, lut_slot_count);
                    graded = linear_to_srgb(lut_lin);
                }
                let span = max(1.0 - toe, 0.1);
                let crushed = clamp(max(graded - vec3<f32>(toe), vec3<f32>(0.0)) / span, vec3<f32>(0.0), vec3<f32>(1.0));
                let toe_lift = toe * 0.28;
                graded = clamp(vec3<f32>(toe_lift) + crushed * (white_cap - toe_lift), vec3<f32>(0.0), vec3<f32>(1.0));
                if dither_amp > 1e-6 {
                    let h0 = hash_u32_2d(px_x, px_y, layer_seed);
                    let h1 = pcg_hash_u32(h0 ^ 0x5555AAAAu);
                    let tri = hash_u32_to_f32(h0) - hash_u32_to_f32(h1);
                    let d = tri * dither_amp;
                    graded = clamp(graded + vec3<f32>(d), vec3<f32>(0.0), vec3<f32>(1.0));
                }
                cur = blend_rgb(base, graded, blend_mode, strength * layer_op * mask, layer_fill);
            }
        } else if kind == 17u {
            // GradientMap
            var mapped = eval_gradient_stops(li, layer.extra.z, luma);
            let preserve_luma = clamp(layer.p0.x, 0.0, 1.0);
            if preserve_luma > 1e-4 {
                let pl = set_lum_pdf(mapped, luma);
                mapped = mix(mapped, pl, preserve_luma);
            }
            cur = blend_rgb(base, mapped, blend_mode, layer_op * mask, layer_fill);
        } else if kind == 18u {
            // Halftone
            let cov = eval_procedural_halftone(
                uv,
                wf,
                hf,
                layer.extra.z,
                layer.p0.x,
                layer.p0.y,
                layer.p0.z,
                layer.p0.w,
                luma,
            );
            let ink_color = layer.p1.xyz;
            let cm = clamp(layer.p1.w, 0.0, 1.0);
            let paper_color = layer.p2.xyz;
            let mono = mix(ink_color, paper_color, cov);
            let tinted = mono * (1.0 - cm) + (base * (0.35 + 0.65 * cov)) * cm;
            cur = blend_rgb(base, tinted, blend_mode, layer_op * mask, layer_fill);
        } else if kind == 19u {
            // BorderFrame (in crop tool mode, keep border strictly inside active crop window)
            if in_crop {
                let brd = eval_procedural_border(
                    uv,
                    wf,
                    hf,
                    layer.extra.z,
                    layer.p0.x,
                    layer.p0.y,
                    layer.p0.z,
                    layer.p0.w,
                    layer.p1.w,
                    layer_seed,
                );
                let cov = brd.x;
                let shadow_mul = brd.y;
                if cov > 1e-4 || (1.0 - shadow_mul) > 1e-5 {
                    let shadowed = base * shadow_mul;
                    var framed = shadowed;
                    if cov > 1e-4 {
                        framed = mix(shadowed, layer.p1.xyz, cov);
                    }
                    cur = blend_rgb(base, framed, blend_mode, layer_op * mask, layer_fill);
                }
            }
        }
    }

    return cur;
}

// ── Geometry & Viewer-Only Helpers (Mirrors develop.wgsl) ───────────────────

fn sample_photo(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(photo_tex, linear_sampler, uv, 0.0).rgb;
}

fn apply_keystone_uv(ori_uv: vec2<f32>) -> vec2<f32> {
    let amount = clamp(u.geo_keystone.w, 0.0, 1.0);
    let kv = clamp(u.geo_keystone.x, -1.0, 1.0) * amount * 0.45;
    let kh = clamp(u.geo_keystone.y, -1.0, 1.0) * amount * 0.45;
    let ka = clamp(u.geo_keystone.z, -0.5, 1.0);
    let ks = clamp(u.optics_ext.w, -1.0, 1.0) * amount * 0.30;
    if abs(kv) <= 1e-6 && abs(kh) <= 1e-6 && abs(ka) <= 1e-6 && abs(ks) <= 1e-6 {
        return ori_uv;
    }
    let x = ori_uv.x - 0.5;
    let y = ori_uv.y - 0.5;
    let inv_a = 1.0 / (1.0 + ka * 0.5);
    let y_a = y * inv_a;
    let w = max(1.0 + kv * y_a + kh * x, 0.15);
    let w_min = max(1.0 - abs(kv) * 0.5 * inv_a - abs(kh) * 0.5, 0.20);
    let auto_scale = w_min / max(inv_a, 1.0) / (1.0 + abs(ks) * inv_a);
    let x_s = x + ks * y_a;
    return vec2<f32>(0.5 + (x_s * auto_scale) / w, 0.5 + (y_a * auto_scale) / w);
}

fn apply_lens_distortion_uv(uv: vec2<f32>, distortion: f32, src_w: f32, src_h: f32) -> vec2<f32> {
    let d = clamp(distortion, -1.0, 1.0);
    if abs(d) <= 1e-6 {
        return uv;
    }
    let min_dim = min(max(src_w, 1.0), max(src_h, 1.0));
    let dx = (uv.x - 0.5) * (max(src_w, 1.0) / min_dim);
    let dy = (uv.y - 0.5) * (max(src_h, 1.0) / min_dim);
    let r2 = dx * dx + dy * dy;
    let k1 = d * 0.24;
    let k2 = d * 0.06;
    let s_fit = 1.0 / (1.0 + max(k1, 0.0) * 0.5 + max(k2, 0.0) * 0.25);
    let scale = (1.0 + k1 * r2 + k2 * r2 * r2) * s_fit;
    return vec2<f32>(
        0.5 + dx * scale * (min_dim / max(src_w, 1.0)),
        0.5 + dy * scale * (min_dim / max(src_h, 1.0)),
    );
}

fn oriented_to_source_uv(ori_uv: vec2<f32>, ori_w: f32, ori_h: f32) -> vec2<f32> {
    let theta = u.geo_xform.x;
    var uv = apply_keystone_uv(ori_uv);
    if abs(theta) > 1e-6 {
        let c = cos(theta);
        let s = sin(theta);
        let px = (uv.x - 0.5) * ori_w;
        let py = (uv.y - 0.5) * ori_h;
        let rx = px * c + py * s;
        let ry = -px * s + py * c;
        uv = vec2<f32>(rx / ori_w + 0.5, ry / ori_h + 0.5);
    }
    if u.geo_xform.z > 0.5 {
        uv.x = 1.0 - uv.x;
    }
    if u.geo_xform.w > 0.5 {
        uv.y = 1.0 - uv.y;
    }
    let rot_q = u32(round(u.geo_xform.y)) % 4u;
    if rot_q == 1u {
        return vec2<f32>(uv.y, 1.0 - uv.x);
    } else if rot_q == 2u {
        return vec2<f32>(1.0 - uv.x, 1.0 - uv.y);
    } else if rot_q == 3u {
        return vec2<f32>(1.0 - uv.y, uv.x);
    }
    return uv;
}

fn ellipse_dist_px(q: vec2<f32>, ab: vec2<f32>) -> f32 {
    let n = q / max(ab, vec2<f32>(1e-4));
    let l = max(length(n), 1e-6);
    let g = max(length(n / max(ab, vec2<f32>(1e-4))) / l, 1e-6);
    return abs(l - 1.0) / g;
}

fn segment_dist(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return length(p - (a + ab * t));
}

fn grid_orient_map(o: u32, uv: vec2<f32>) -> vec2<f32> {
    var p = uv;
    if (o & 2u) != 0u { p.y = 1.0 - p.y; }
    if (o & 1u) != 0u { p.x = 1.0 - p.x; }
    if (o & 4u) != 0u { p = p.yx; }
    return p;
}

fn golden_spiral_dist_px(c_uv: vec2<f32>, canon_px: vec2<f32>) -> f32 {
    let phi = 1.6180339887;
    let g = vec2<f32>(c_uv.x * phi, c_uv.y);
    let px_per_unit = vec2<f32>(canon_px.x / phi, canon_px.y);
    var x0 = 0.0;
    var y0 = 0.0;
    var w = phi;
    var h = 1.0;
    var best = 1e9;
    for (var k = 0u; k < 12u; k = k + 1u) {
        var sq_min = vec2<f32>(0.0);
        var side = 0.0;
        var centre = vec2<f32>(0.0);
        let step = k % 4u;
        if step == 0u {
            side = h; sq_min = vec2<f32>(x0, y0); centre = vec2<f32>(x0 + side, y0 + side); x0 = x0 + side; w = w - side;
        } else if step == 1u {
            side = w; sq_min = vec2<f32>(x0, y0); centre = vec2<f32>(x0, y0 + side); y0 = y0 + side; h = h - side;
        } else if step == 2u {
            side = h; sq_min = vec2<f32>(x0 + w - side, y0); centre = vec2<f32>(x0 + w - side, y0); w = w - side;
        } else {
            side = w; sq_min = vec2<f32>(x0, y0 + h - side); centre = vec2<f32>(x0 + side, y0 + h - side); h = h - side;
        }
        let margin = 2.0 / max(min(px_per_unit.x, px_per_unit.y), 1e-4);
        let lo = sq_min - vec2<f32>(margin);
        let hi = sq_min + vec2<f32>(side + margin);
        if all(g >= lo) && all(g <= hi) {
            let q = (g - centre) * px_per_unit;
            best = min(best, ellipse_dist_px(q, vec2<f32>(side) * px_per_unit));
        }
    }
    return best;
}

fn golden_triangles_dist_px(c_uv: vec2<f32>, crop_px: vec2<f32>) -> f32 {
    let p = c_uv * crop_px;
    let a = vec2<f32>(0.0, 0.0);
    let b = crop_px;
    let ab = b - a;
    let inv = 1.0 / max(dot(ab, ab), 1e-6);
    let c = vec2<f32>(crop_px.x, 0.0);
    let d = vec2<f32>(0.0, crop_px.y);
    let fc = a + ab * (dot(c - a, ab) * inv);
    let fd = a + ab * (dot(d - a, ab) * inv);
    return min(segment_dist(p, a, b), min(segment_dist(p, c, fc), segment_dist(p, d, fd)));
}

fn apply_composition_grid(base_rgb: vec3<f32>, local_uv: vec2<f32>, box_px: vec2<f32>, grid_mode: u32) -> vec3<f32> {
    var rgb = base_rgb;
    let local_u = local_uv.x;
    let local_v = local_uv.y;
    let grid_orient = (grid_mode >> 3u) & 7u;
    let guide_mode = grid_mode & 7u;
    if guide_mode == 4u || guide_mode == 5u {
        var d_px = 1e9;
        if guide_mode == 4u {
            let c_uv = grid_orient_map(grid_orient, local_uv);
            let canon_px = select(box_px, box_px.yx, (grid_orient & 4u) != 0u);
            d_px = golden_spiral_dist_px(c_uv, canon_px);
        } else {
            let tri_uv = grid_orient_map(grid_orient & 3u, local_uv);
            d_px = golden_triangles_dist_px(tri_uv, box_px);
        }
        if d_px < 0.85 {
            rgb = mix(rgb, vec3<f32>(0.85, 0.87, 0.90), 0.42);
        }
    } else if guide_mode == 1u || guide_mode == 2u {
        let g1 = select(0.381966, 1.0 / 3.0, guide_mode == 1u);
        let g2 = 1.0 - g1;
        let dv = min(abs(local_u - g1), abs(local_u - g2)) * box_px.x;
        let dh = min(abs(local_v - g1), abs(local_v - g2)) * box_px.y;
        if min(dv, dh) < 0.85 {
            rgb = mix(rgb, vec3<f32>(0.85, 0.87, 0.90), 0.42);
        }
    } else if guide_mode == 3u {
        let diag_len = max(length(box_px), 1.0);
        let scale = (box_px.x * box_px.y) / diag_len;
        let d1 = abs(local_u - local_v) * scale;
        let d2 = abs(local_u + local_v - 1.0) * scale;
        if min(d1, d2) < 0.85 {
            rgb = mix(rgb, vec3<f32>(0.85, 0.87, 0.90), 0.42);
        }
    }
    return rgb;
}

fn apply_crop_overlay(base_rgb: vec3<f32>, ori_uv: vec2<f32>, crop: vec4<f32>, frame_px_size: vec2<f32>, grid_mode: u32) -> vec3<f32> {
    let local_u = (ori_uv.x - crop.x) / max(crop.z, 1e-5);
    let local_v = (ori_uv.y - crop.y) / max(crop.w, 1e-5);
    let in_crop = local_u >= 0.0 && local_u <= 1.0 && local_v >= 0.0 && local_v <= 1.0;
    if !in_crop {
        return base_rgb * 0.22;
    }
    let crop_px = crop.zw * frame_px_size;
    let dx_edge = min(local_u, 1.0 - local_u) * crop_px.x;
    let dy_edge = min(local_v, 1.0 - local_v) * crop_px.y;
    var rgb = apply_composition_grid(base_rgb, vec2<f32>(local_u, local_v), crop_px, grid_mode);
    let near_corner_x = dx_edge < 18.0;
    let near_corner_y = dy_edge < 18.0;
    if (dx_edge < 3.5 && near_corner_y) || (dy_edge < 3.5 && near_corner_x) {
        rgb = vec3<f32>(0.96, 0.97, 0.99);
    } else if dx_edge < 1.5 || dy_edge < 1.5 {
        rgb = mix(rgb, vec3<f32>(0.92, 0.94, 0.98), 0.88);
    }
    return rgb;
}

fn proof_out_of_rgb_gamut(t: vec3<f32>) -> bool {
    let eps = 1e-3;
    return any(t < vec3<f32>(-eps)) || any(t > vec3<f32>(1.0 + eps));
}

fn soft_proof_pixel(rgb: vec3<f32>, profile: u32, ink_limit: f32) -> vec4<f32> {
    if profile == 1u {
        let oog = select(0.0, 1.0, proof_out_of_rgb_gamut(rgb));
        return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), oog);
    }
    if profile == 2u || profile == 3u {
        var fwd = mat3x3<f32>(
            vec3<f32>(0.822462, 0.0331942, 0.0170826),
            vec3<f32>(0.177538, 0.9668058, 0.0723974),
            vec3<f32>(0.0, 0.0, 0.910520),
        );
        var inv = mat3x3<f32>(
            vec3<f32>(1.2249401, -0.04205695, -0.01963751),
            vec3<f32>(-0.2249401, 1.0420569, -0.078636),
            vec3<f32>(0.0, 0.0, 1.0982735),
        );
        if profile == 3u {
            fwd = mat3x3<f32>(
                vec3<f32>(0.7151256, 0.0, 0.0),
                vec3<f32>(0.2848744, 1.0, 0.0411619),
                vec3<f32>(0.0, 0.0, 0.9588381),
            );
            inv = mat3x3<f32>(
                vec3<f32>(1.3983558, 0.0, 0.0),
                vec3<f32>(-0.39835576, 1.0, -0.04292894),
                vec3<f32>(0.0, 0.0, 1.0429289),
            );
        }
        let t = fwd * rgb;
        let oog = select(0.0, 1.0, proof_out_of_rgb_gamut(t));
        let back = inv * clamp(t, vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(max(back, vec3<f32>(0.0)), oog);
    }
    let s = linear_to_srgb(rgb);
    let k = 1.0 - max(s.r, max(s.g, s.b));
    var cmy = vec3<f32>(0.0);
    if k < 1.0 - 1e-6 {
        cmy = clamp((vec3<f32>(1.0) - s - vec3<f32>(k)) / max(1.0 - k, 1e-5), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let paper = vec3<f32>(0.955, 0.950, 0.925);
    let kd = 0.90;
    let kt = 1.0 - kd * k;
    var absorb = array<vec3<f32>, 3>(
        vec3<f32>(0.95, 0.22, 0.06),
        vec3<f32>(0.08, 0.92, 0.30),
        vec3<f32>(0.02, 0.06, 0.90),
    );
    let target_t = clamp((kd * s + vec3<f32>(1.0 - kd)) / max(kt, 1e-5), vec3<f32>(0.0), vec3<f32>(1.0));
    for (var it = 0; it < 6; it = it + 1) {
        let prev = cmy;
        var next = vec3<f32>(0.0);
        for (var ch = 0; ch < 3; ch = ch + 1) {
            var others = 1.0;
            for (var i = 0; i < 3; i = i + 1) {
                if i != ch {
                    others = others * (1.0 - absorb[i][ch] * prev[i]);
                }
            }
            let own_t = target_t[ch] / max(others, 1e-4);
            next[ch] = clamp((1.0 - own_t) / max(absorb[ch][ch], 1e-5), 0.0, 1.0);
        }
        cmy = next;
    }
    let limit = clamp(ink_limit, 1.5, 4.0);
    let cmy_sum = cmy.x + cmy.y + cmy.z;
    let total = cmy_sum + k;
    var tac_limited = false;
    if total > limit && cmy_sum > 1e-6 {
        cmy = cmy * clamp(max(limit - k, 0.0) / max(cmy_sum, 1e-5), 0.0, 1.0);
        tac_limited = total - limit > 0.005;
    }
    let printed = paper * kt
        * (vec3<f32>(1.0) - absorb[0] * cmy.x)
        * (vec3<f32>(1.0) - absorb[1] * cmy.y)
        * (vec3<f32>(1.0) - absorb[2] * cmy.z);
    let black = paper * (1.0 - kd);
    let rel = (printed - black) / max(paper - black, vec3<f32>(1e-5));
    let dev = abs(rel - s);
    let oog = tac_limited || max(dev.x, max(dev.y, dev.z)) > 0.04;
    let lin = srgb_to_linear(printed);
    return vec4<f32>(lin, select(0.0, 1.0, oog));
}

fn apply_soft_proof(rgb: vec3<f32>) -> vec3<f32> {
    let profile = u32(round(u.soft_proof.x));
    if profile == 0u || profile > 4u {
        return rgb;
    }
    let p = soft_proof_pixel(rgb, profile, u.soft_proof.z);
    if u.soft_proof.y > 0.5 && p.w > 0.5 {
        return mix(p.xyz, vec3<f32>(0.80, 0.02, 0.62), 0.85);
    }
    return p.xyz;
}

// ── Fragment Entry Point ────────────────────────────────────────────────────

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let matte_linear = vec3<f32>(0.00605, 0.00605, 0.00605);

    let slot_w = max(u.slot_rect.z, 1.0);
    let slot_h = max(u.slot_rect.w, 1.0);
    let img_w = max(u.dims.z, 1.0);
    let img_h = max(u.dims.w, 1.0);

    // 120Hz GPU Loupe magnification
    let loupe_active = u.viewport_extra.y > 0.5 && u.loupe_params.w > 1.0;
    let slot_px = in.slot_uv * vec2<f32>(slot_w, slot_h);
    let loupe_center_px = u.loupe_params.xy * vec2<f32>(slot_w, slot_h);
    let loupe_delta = slot_px - loupe_center_px;
    let loupe_dist = length(loupe_delta);
    let loupe_r = u.loupe_params.w;
    let in_loupe = loupe_active && loupe_dist < loupe_r;
    var eval_slot_uv = in.slot_uv;
    if in_loupe {
        let loupe_zoom = max(u.loupe_params.z, 1.25);
        let mag_px = loupe_center_px + loupe_delta / loupe_zoom;
        eval_slot_uv = mag_px / vec2<f32>(slot_w, slot_h);
    }

    let rot_q = u32(round(u.geo_xform.y)) % 4u;
    let swap_axes = (rot_q % 2u) == 1u;
    let ori_w = select(img_w, img_h, swap_axes);
    let ori_h = select(img_h, img_w, swap_axes);

    let cx = clamp(u.geo_crop.x, 0.0, 0.99);
    let cy = clamp(u.geo_crop.y, 0.0, 0.99);
    let crop = vec4<f32>(
        cx,
        cy,
        clamp(u.geo_crop.z, 0.01, max(1.0 - cx, 0.01)),
        clamp(u.geo_crop.w, 0.01, max(1.0 - cy, 0.01)),
    );
    let crop_mode = u.overlay_flags.z > 0.5;
    let frame_w = select(max(ori_w * crop.z, 1.0), ori_w, crop_mode);
    let frame_h = select(max(ori_h * crop.w, 1.0), ori_h, crop_mode);

    let pad = 28.0;
    let avail_w = max(slot_w - pad * 2.0, 1.0);
    let avail_h = max(slot_h - pad * 2.0, 1.0);
    let fit_scale = min(avail_w / frame_w, avail_h / frame_h);
    let fitted_w = frame_w * fit_scale;
    let fitted_h = frame_h * fit_scale;

    let zoom = max(u.camera.x, 0.05);
    let pan_px = u.camera.yz * vec2<f32>(slot_w, slot_h) * 0.5;
    let rot = u.camera.w;
    let cs = cos(-rot);
    let sn = sin(-rot);

    let p_slot = (eval_slot_uv - vec2<f32>(0.5)) * vec2<f32>(slot_w, slot_h) - pan_px;
    let p_rot = vec2<f32>(p_slot.x * cs - p_slot.y * sn, p_slot.x * sn + p_slot.y * cs);
    let frame_px_size = vec2<f32>(fitted_w, fitted_h) * zoom;
    let frame_uv = p_rot / frame_px_size + vec2<f32>(0.5);

    var out_linear = matte_linear;

    let in_frame = frame_uv.x >= 0.0 && frame_uv.x <= 1.0 && frame_uv.y >= 0.0 && frame_uv.y <= 1.0;
    if in_frame {
        let ori_uv = select(crop.xy + frame_uv * crop.zw, frame_uv, crop_mode);
        let raw_img_uv = oriented_to_source_uv(ori_uv, ori_w, ori_h);
        let raw_in_source = raw_img_uv.x >= 0.0 && raw_img_uv.x <= 1.0 && raw_img_uv.y >= 0.0 && raw_img_uv.y <= 1.0;
        let hide_zoom = clamp(u.optics_ext.z, 0.25, 1.0);
        let img_uv = apply_lens_distortion_uv(
            vec2<f32>(0.5) + (raw_img_uv - vec2<f32>(0.5)) * hide_zoom,
            u.lens.x,
            img_w,
            img_h,
        );
        let in_source = img_uv.x >= 0.0 && img_uv.x <= 1.0 && img_uv.y >= 0.0 && img_uv.y <= 1.0;

        let show_original = u.flags.z > 0.5;
        let split_enabled = u.flags.x > 0.5;
        let split_pos = u.flags.y;
        let is_before = show_original || (split_enabled && eval_slot_uv.x < split_pos);

        if is_before {
            if raw_in_source {
                let src = sample_photo(raw_img_uv);
                out_linear = filmic_tonemap(src);
            }
        } else {
            let hdr_sample = textureSampleLevel(hdr_tex, linear_sampler, frame_uv, 0.0);
            let hdr_rgb = select(
                vec3<f32>(0.0),
                max(hdr_sample.rgb, vec3<f32>(0.0)),
                hdr_sample.rgb >= vec3<f32>(0.0),
            );
            let curve_mode = u32(round(u.levels_b_out_curve.z));
            let mapped_lin = filmic_tonemap_curve(hdr_rgb, curve_mode);
            let srgb_start = linear_to_srgb(mapped_lin);
            let crop_uv = select(
                frame_uv,
                (ori_uv - crop.xy) / max(crop.zw, vec2<f32>(1e-5)),
                crop_mode,
            );
            let in_crop = !crop_mode
                || (crop_uv.x >= 0.0 && crop_uv.x <= 1.0 && crop_uv.y >= 0.0 && crop_uv.y <= 1.0);
            let hdr_w_f = f32(max(creative.header.y, 1u));
            let hdr_h_f = f32(max(creative.header.z, 1u));
            let eval_w = select(hdr_w_f, max(hdr_w_f * crop.z, 1.0), crop_mode);
            let eval_h = select(hdr_h_f, max(hdr_h_f * crop.w, 1.0), crop_mode);
            let srgb_out = evaluate_creative_post_stack(srgb_start, crop_uv, eval_w, eval_h, in_crop);
            out_linear = srgb_to_linear(srgb_out);

            if in_source {
                // Adjustment Layer Mask Overlay Display (1 = Red Rubylith, 2 = Grayscale mask)
                let overlay_mode = i32(round(u.mask_overlay.x));
                let active_li = i32(round(u.mask_overlay.y));
                let l_count = i32(round(u.mask_overlay.z));
                if (overlay_mode == 1 || overlay_mode == 2) && active_li >= 0 && active_li < l_count {
                    let luma_tone = clamp(sqrt(max(luma709(out_linear), 0.0)), 0.0, 1.0);
                    let m_vis = eval_adj_layer_mask_raw(u32(active_li), img_uv, luma_tone);
                    if overlay_mode == 1 {
                        out_linear = mix(out_linear, vec3<f32>(0.85, 0.04, 0.04), m_vis * 0.52);
                    } else {
                        let g = pow(clamp(m_vis, 0.0, 1.0), 2.2);
                        out_linear = vec3<f32>(g, g, g);
                    }
                }
            }
        }

        if (is_before && raw_in_source) || !is_before {
            // Soft proof (viewer-only)
            out_linear = apply_soft_proof(out_linear);

            // Exposure & Shadow Clipping Warning overlay
            if u.overlay_flags.x > 0.5 && in_source {
                let s = linear_to_srgb(out_linear);
                if max(s.r, max(s.g, s.b)) >= 0.992 {
                    out_linear = mix(out_linear, vec3<f32>(0.88, 0.025, 0.025), 0.78);
                } else if s.r <= 0.004 && s.g <= 0.004 && s.b <= 0.004 {
                    out_linear = mix(out_linear, vec3<f32>(0.03, 0.16, 0.88), 0.78);
                }
            }

            // Focus Mask overlay
            if u.overlay_flags.y > 0.5 && in_source {
                let texel = vec2<f32>(1.0 / img_w, 1.0 / img_h);
                let l_c = sqrt(max(luma709(sample_photo(img_uv)), 0.0));
                let l_l = sqrt(max(luma709(sample_photo(img_uv - vec2<f32>(texel.x, 0.0))), 0.0));
                let l_r = sqrt(max(luma709(sample_photo(img_uv + vec2<f32>(texel.x, 0.0))), 0.0));
                let l_u = sqrt(max(luma709(sample_photo(img_uv - vec2<f32>(0.0, texel.y))), 0.0));
                let l_d = sqrt(max(luma709(sample_photo(img_uv + vec2<f32>(0.0, texel.y))), 0.0));
                let gx = l_r - l_l;
                let gy = l_d - l_u;
                let lap = abs(4.0 * l_c - (l_l + l_r + l_u + l_d));
                let acutance = sqrt(gx * gx + gy * gy) + lap * 0.5;
                let focus_alpha = smoothstep(0.065, 0.16, acutance);
                if focus_alpha > 0.01 {
                    out_linear = mix(out_linear, vec3<f32>(0.05, 0.78, 0.18), focus_alpha * 0.82);
                }
            }

            // Before/After divider line
            if split_enabled && !show_original {
                let dist_px = abs(eval_slot_uv.x - split_pos) * slot_w;
                if dist_px < 1.25 {
                    out_linear = vec3<f32>(0.92, 0.94, 0.98);
                }
            }
        }

        let grid_mode = u32(round(u.overlay_flags.w));
        if crop_mode {
            out_linear = apply_crop_overlay(out_linear, ori_uv, crop, frame_px_size, grid_mode);
        } else if (grid_mode & 7u) != 0u {
            out_linear = apply_composition_grid(out_linear, frame_uv, frame_px_size, grid_mode);
        }
    } else {
        let half_ext = frame_px_size * 0.5;
        let d = abs(p_rot) - half_ext;
        let edge_dist = max(d.x, d.y);
        if edge_dist >= 0.0 && edge_dist < 1.5 {
            out_linear = vec3<f32>(0.035, 0.037, 0.042);
        }
    }

    // 120Hz GPU Loupe chrome
    if loupe_active && loupe_dist <= loupe_r + 3.5 {
        let rim_dist = abs(loupe_dist - loupe_r);
        if loupe_dist > loupe_r + 1.0 {
            let sh_t = clamp((loupe_dist - (loupe_r + 1.0)) / 2.5, 0.0, 1.0);
            out_linear *= mix(0.45, 1.0, sh_t);
        } else if rim_dist <= 1.25 {
            let rim_a = 1.0 - smoothstep(0.65, 1.25, rim_dist);
            out_linear = mix(out_linear, vec3<f32>(0.74, 0.76, 0.80), rim_a * 0.92);
        } else if loupe_dist > loupe_r - 2.25 && loupe_dist < loupe_r - 1.25 {
            out_linear = mix(out_linear, vec3<f32>(0.02, 0.02, 0.025), 0.55);
        } else if loupe_dist < 3.0 {
            if loupe_dist < 1.5 {
                out_linear = mix(out_linear, vec3<f32>(0.90, 0.92, 0.96), 0.88);
            } else {
                out_linear = mix(out_linear, vec3<f32>(0.02, 0.02, 0.025), 0.65);
            }
        }
    }

    if u.flags.w > 0.5 {
        return vec4<f32>(linear_to_srgb(out_linear), 1.0);
    }
    return vec4<f32>(clamp(out_linear, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
