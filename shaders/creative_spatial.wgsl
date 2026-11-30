// Pass 2 — Pre-Tonemap Scene-Referred Linear Optical Stack & 5-Level Karis Spatial Pyramid.
// Mirrors `crates/core/src/creative_math.rs` (`SPATIAL_PYRAMID_REF_LONG_EDGE`,
// `spatial_pyramid_dims`, `spatial_pyramid_level_weights`, `build_spatial_pyramid_cpu`,
// `sample_pyramid_tent_blur`, `pre_tonemap_blend_if_luma`, and `PreparedPreCreativeLayer`) 1:1.

const SPATIAL_PYRAMID_REF_LONG_EDGE: f32 = 1024.0;

struct SpatialPassUniform {
    // [kind, flags, mask_tile_idx, _unused]
    // kind:
    //   0 = extract_halation_bright (with reference-size area downsample into pyr0)
    //   1 = extract_bloom_bright (with reference-size area downsample into pyr0)
    //   2 = downsample (karis when flags bit 0 == 1)
    //   3 = apply_halation
    //   4 = apply_bloom
    //   5 = apply_lens_blur (linear_band when flags bit 0 == 1)
    //   6 = apply_chromatic_dispersion
    //   7 = extract_linear_copy (for LensBlur into reference-size pyr0)
    // flags:
    //   bit 0 (1u):   karis (downsample) / linear_band (lens_blur)
    //   bit 1 (2u):   mask_inverted
    //   bit 2 (4u):   has_any_mask
    //   bit 3 (8u):   has_spatial_mask
    //   bit 7 (128u): has_blend_if
    header: vec4<u32>,
    // [dst_w, dst_h, src_w, src_h]
    dims: vec4<u32>,
    // [pyr0_w, pyr0_h, 0.0, 0.0]
    pyr_dims_0: vec4<f32>,
    // [pyr1_w, pyr1_h, pyr2_w, pyr2_h]
    pyr_dims_a: vec4<f32>,
    // [pyr3_w, pyr3_h, pyr4_w, pyr4_h]
    pyr_dims_b: vec4<f32>,
    // Active crop rect inside HDR frame: [cx, cy, cw, ch] ([0, 0, 1, 1] outside crop tool mode)
    crop_rect: vec4<f32>,
    // BlendIfRange: [black_lo, black_hi, white_lo, white_hi]
    blend_if: vec4<f32>,
    // Ordered mask chain (up to 4 items): each u32 packs kind (0..2) | (op << 2) | (inverted << 4)
    mask_ops: vec4<u32>,
    // Per-item LumaRange parameters [low, high, low_falloff, high_falloff]
    luma_masks: array<vec4<f32>, 4>,
    p0: vec4<f32>,
    p1: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> sp: SpatialPassUniform;

@group(0) @binding(1)
var src_tex: texture_2d<f32>;

@group(0) @binding(2)
var linear_sampler: sampler;

@group(0) @binding(3)
var pyr0_tex: texture_2d<f32>;

@group(0) @binding(4)
var pyr1_tex: texture_2d<f32>;

@group(0) @binding(5)
var pyr2_tex: texture_2d<f32>;

@group(0) @binding(6)
var pyr3_tex: texture_2d<f32>;

@group(0) @binding(7)
var pyr4_tex: texture_2d<f32>;

@group(0) @binding(8)
var creative_mask_atlas: texture_2d_array<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    let p = vec2<f32>(f32((vid << 1u) & 2u), f32(vid & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    out.uv = p;
    return out;
}

fn sanitize_hdr(rgb: vec3<f32>) -> vec3<f32> {
    return select(vec3<f32>(0.0), min(rgb, vec3<f32>(65504.0)), rgb >= vec3<f32>(0.0));
}

fn luma709_lin(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn pre_tonemap_blend_if_luma(linear_rgb: vec3<f32>) -> f32 {
    let y = max(dot(linear_rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0);
    return clamp(y / (1.0 + y), 0.0, 1.0);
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

fn linear_to_srgb_ch(x: f32) -> f32 {
    let c = clamp(x, 0.0, 1.0);
    if c <= 0.0031308 {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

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

fn eval_creative_mask(uv: vec2<f32>, luma_tone: f32) -> f32 {
    let flags = sp.header.y;
    let mask_inv = (flags & 2u) != 0u;
    let has_any = (flags & 4u) != 0u;
    if !has_any {
        return select(1.0, 0.0, mask_inv);
    }
    let has_spatial = (flags & 8u) != 0u;
    var spatial_vals = vec4<f32>(0.0);
    if has_spatial {
        spatial_vals = sample_creative_mask_tile(sp.header.z, uv);
    }

    var m = 0.0;
    var initialized = false;
    for (var k: u32 = 0u; k < 4u; k = k + 1u) {
        let item_meta = sp.mask_ops[k];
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
            let lm = sp.luma_masks[k];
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

// ── Layout A Entry Points (sp + src_tex only) ───────────────────────────────

fn extract_pixel(raw_px: vec3<f32>, kind: u32) -> vec3<f32> {
    let px = sanitize_hdr(raw_px);
    if kind == 7u {
        // Direct linear copy for LensBlur
        return px;
    }
    let y = luma709_lin(px);
    if kind == 0u {
        // Halation bright extraction
        let thresh = max(sp.p0.x, 0.1);
        let red_shift = sp.p0.y;
        let knee = thresh * 0.25;
        let soft = clamp((y - thresh + knee) / max(2.0 * knee, 1e-4), 0.0, 1.0);
        let excess = max(y - thresh, 0.0) + soft * soft * knee * 0.5;
        if excess > 1e-5 {
            let scale = excess / max(y, 1e-4);
            return vec3<f32>(
                px.r * scale * (1.0 + 0.8 * red_shift),
                px.g * scale * (0.45 + 0.35 * (1.0 - red_shift)),
                px.b * scale * 0.15,
            );
        }
        return vec3<f32>(0.0);
    }

    // Bloom bright extraction (kind == 1u)
    let thresh = max(sp.p0.x, 0.05);
    let knee = thresh * 0.35;
    let soft = clamp((y - thresh + knee) / max(2.0 * knee, 1e-4), 0.0, 1.0);
    let excess = max(y - thresh, 0.0) + soft * soft * knee * 0.5;
    if excess > 1e-5 {
        let scale = excess / max(y, 1e-4);
        return px * scale;
    }
    return vec3<f32>(0.0);
}

@fragment
fn fs_extract_bright(in: VsOut) -> @location(0) vec4<f32> {
    let src_dims = vec2<i32>(textureDimensions(src_tex, 0));
    let dst_dims = vec2<i32>(i32(max(sp.dims.x, 1u)), i32(max(sp.dims.y, 1u)));
    let dx = clamp(i32(floor(in.pos.x)), 0, dst_dims.x - 1);
    let dy = clamp(i32(floor(in.pos.y)), 0, dst_dims.y - 1);
    let kind = sp.header.x;

    if dst_dims.x == src_dims.x && dst_dims.y == src_dims.y {
        let px = textureLoad(src_tex, vec2<i32>(dx, dy), 0).rgb;
        return vec4<f32>(extract_pixel(px, kind), 1.0);
    }

    // Energy-conserving area/box downsample into reference pyramid level 0,
    // matching `build_spatial_pyramid_from_fn` in `crates/core/src/creative_math.rs` 1:1.
    let sx0 = (dx * src_dims.x + dst_dims.x - 1) / dst_dims.x;
    let sx1 = min(max(((dx + 1) * src_dims.x + dst_dims.x - 1) / dst_dims.x, sx0 + 1), src_dims.x);
    let sy0 = (dy * src_dims.y + dst_dims.y - 1) / dst_dims.y;
    let sy1 = min(max(((dy + 1) * src_dims.y + dst_dims.y - 1) / dst_dims.y, sy0 + 1), src_dims.y);

    var sum = vec3<f32>(0.0);
    var cnt = 0.0;
    for (var sy: i32 = sy0; sy < sy1; sy = sy + 1) {
        for (var sx: i32 = sx0; sx < sx1; sx = sx + 1) {
            let px = textureLoad(src_tex, vec2<i32>(sx, sy), 0).rgb;
            sum += extract_pixel(px, kind);
            cnt += 1.0;
        }
    }
    let out_rgb = select(vec3<f32>(0.0), sum / max(cnt, 1.0), cnt > 0.0);
    return vec4<f32>(out_rgb, 1.0);
}

@fragment
fn fs_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let prev_dims = vec2<i32>(textureDimensions(src_tex, 0));
    let max_coord = prev_dims - vec2<i32>(1);
    let x = i32(floor(in.pos.x));
    let y = i32(floor(in.pos.y));
    let sx = x * 2;
    let sy = y * 2;
    let karis = (sp.header.y & 1u) != 0u;

    var sum = vec3<f32>(0.0);
    var w_sum = 0.0;
    for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
        for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
            var base_w = 1.0;
            if dx == 0 && dy == 0 {
                base_w = 4.0;
            } else if dx == 0 || dy == 0 {
                base_w = 2.0;
            }
            let c_coord = clamp(vec2<i32>(sx + dx, sy + dy), vec2<i32>(0), max_coord);
            let c = sanitize_hdr(textureLoad(src_tex, c_coord, 0).rgb);
            var kw = base_w;
            if karis {
                let peak = max(max(c.r, c.g), max(c.b, 0.0));
                kw = base_w / (1.0 + peak);
            }
            sum += c * kw;
            w_sum += kw;
        }
    }
    let inv = select(0.0, 1.0 / max(w_sum, 1e-6), w_sum > 1e-6);
    return vec4<f32>(sum * inv, 1.0);
}

// ── Layout B Entry Point (Apply Pre-Tonemap Optical Layer) ──────────────────

fn sample_tent_level(tex: texture_2d<f32>, uv: vec2<f32>, lvl_size: vec2<f32>) -> vec3<f32> {
    let d = vec2<f32>(1.0 / max(lvl_size.x, 1.0), 1.0 / max(lvl_size.y, 1.0));
    let zero = vec2<f32>(0.0);
    let one = vec2<f32>(1.0);
    var tent = vec3<f32>(0.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(-d.x, -d.y), zero, one), 0.0).rgb * (1.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(0.0, -d.y), zero, one), 0.0).rgb * (2.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(d.x, -d.y), zero, one), 0.0).rgb * (1.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(-d.x, 0.0), zero, one), 0.0).rgb * (2.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv, zero, one), 0.0).rgb * (4.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(d.x, 0.0), zero, one), 0.0).rgb * (2.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(-d.x, d.y), zero, one), 0.0).rgb * (1.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(0.0, d.y), zero, one), 0.0).rgb * (2.0 / 16.0);
    tent += textureSampleLevel(tex, linear_sampler, clamp(uv + vec2<f32>(d.x, d.y), zero, one), 0.0).rgb * (1.0 / 16.0);
    return tent;
}

fn sample_pyramid_tent_blur(uv: vec2<f32>, radius: f32) -> vec3<f32> {
    let r = clamp(radius, 0.05, 2.0);
    var ref_w = array<f32, 4>(
        clamp(1.0 - abs(r - 0.25) * 0.6, 0.15, 1.0),
        0.5 + 0.5 * min(r * 1.1, 1.0),
        clamp(r * 0.85, 0.05, 1.0),
        clamp((r - 0.2) * 0.95, 0.0, 1.0),
    );
    let pyr0_size = sp.pyr_dims_0.xy;
    let long_edge = max(max(pyr0_size.x, pyr0_size.y), 1.0);
    let shift = log2(max(SPATIAL_PYRAMID_REF_LONG_EDGE / long_edge, 1.0));

    var weights = array<f32, 5>(0.0, 0.0, 0.0, 0.0, 0.0);
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let w = ref_w[i];
        if w <= 1e-5 {
            continue;
        }
        let lvl_t = clamp(f32(i + 1u) - shift, 0.0, 4.0);
        let lo = u32(floor(lvl_t));
        let hi = min(lo + 1u, 4u);
        let frac = lvl_t - f32(lo);
        weights[lo] += w * (1.0 - frac);
        weights[hi] += w * frac;
    }

    var sum = vec3<f32>(0.0);
    var w_tot = 0.0;
    if weights[0] > 1e-4 {
        sum += sample_tent_level(pyr0_tex, uv, pyr0_size) * weights[0];
        w_tot += weights[0];
    }
    if weights[1] > 1e-4 {
        sum += sample_tent_level(pyr1_tex, uv, sp.pyr_dims_a.xy) * weights[1];
        w_tot += weights[1];
    }
    if weights[2] > 1e-4 {
        sum += sample_tent_level(pyr2_tex, uv, sp.pyr_dims_a.zw) * weights[2];
        w_tot += weights[2];
    }
    if weights[3] > 1e-4 {
        sum += sample_tent_level(pyr3_tex, uv, sp.pyr_dims_b.xy) * weights[3];
        w_tot += weights[3];
    }
    if weights[4] > 1e-4 {
        sum += sample_tent_level(pyr4_tex, uv, sp.pyr_dims_b.zw) * weights[4];
        w_tot += weights[4];
    }
    return select(vec3<f32>(0.0), sum / max(w_tot, 1e-6), w_tot > 1e-6);
}

@fragment
fn fs_apply_optics(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(src_tex, 0));
    let coord = clamp(vec2<i32>(floor(in.pos.xy)), vec2<i32>(0), dims - vec2<i32>(1));
    let cur = textureLoad(src_tex, coord, 0);
    let px = sanitize_hdr(cur.rgb);
    let uv = in.uv;
    let crop_xy = sp.crop_rect.xy;
    let crop_zw = max(sp.crop_rect.zw, vec2<f32>(1e-5));
    let creative_uv = (uv - crop_xy) / crop_zw;

    let y_lin = luma709_lin(px);
    let luma_tone = linear_to_srgb_ch(min(y_lin, 1.0));
    let has_blend_if = (sp.header.y & 128u) != 0u;
    let m = eval_creative_mask(creative_uv, luma_tone)
        * eval_blend_if(has_blend_if, sp.blend_if, pre_tonemap_blend_if_luma(px));

    let kind = sp.header.x;
    if kind == 3u {
        // Halation
        if m <= 1e-5 {
            return cur;
        }
        let amount = sp.p0.x;
        let op = sp.p0.y;
        let radius = sp.p0.z;
        let scatter = sp.p0.w;
        let tint = sp.p1.xyz;
        let glow = sample_pyramid_tent_blur(uv, radius);
        let g = amount * op * (0.65 + 0.7 * scatter) * m;
        return vec4<f32>(max(px + glow * tint * g, vec3<f32>(0.0)), cur.a);
    } else if kind == 4u {
        // Bloom
        if m <= 1e-5 {
            return cur;
        }
        let amount = sp.p0.x;
        let op = sp.p0.y;
        let radius = sp.p0.z;
        let warmth = sp.p0.w;
        let contrast_preserve = sp.p1.x;
        let tint = vec3<f32>(
            1.0 + max(warmth, 0.0) * 0.22 - max(-warmth, 0.0) * 0.12,
            1.0 + warmth * 0.04,
            1.0 - max(warmth, 0.0) * 0.16 + max(-warmth, 0.0) * 0.22,
        );
        let glow = sample_pyramid_tent_blur(uv, radius);
        let shadow_guard = 1.0 - contrast_preserve * (1.0 - clamp(y_lin * 4.0, 0.0, 1.0));
        let g = amount * op * 0.6 * m * shadow_guard;
        return vec4<f32>(max(px + glow * tint * g, vec3<f32>(0.0)), cur.a);
    } else if kind == 5u {
        // LensBlur
        let amount = sp.p0.x;
        let op = sp.p0.y;
        let fcx = sp.p0.z;
        let fcy = sp.p0.w;
        let focus_radius = sp.p1.x;
        let feath = max(sp.p1.y, 0.02);
        let sa = sp.p1.z;
        let ca = sp.p1.w;
        let linear_band = (sp.header.y & 1u) != 0u;
        let aspect = (f32(max(sp.dims.x, 1u)) * crop_zw.x)
            / max(f32(max(sp.dims.y, 1u)) * crop_zw.y, 1.0);
        let dx = (creative_uv.x - fcx) * aspect;
        let dy = creative_uv.y - fcy;
        let dist = select(sqrt(dx * dx + dy * dy), abs(dx * sa + dy * ca), linear_band);
        let coc = clamp((dist - focus_radius) / feath, 0.0, 1.0);
        let sm = coc * coc * (3.0 - 2.0 * coc);
        let mix_w = clamp(sm * amount * op * m, 0.0, 1.0);
        if mix_w <= 1e-4 {
            return cur;
        }
        let blurred = sample_pyramid_tent_blur(uv, 0.4 + 1.4 * mix_w);
        return vec4<f32>(mix(px, blurred, mix_w), cur.a);
    } else if kind == 6u {
        // ChromaticDispersion
        let amount = sp.p0.x;
        let op = sp.p0.y;
        let radial_falloff = sp.p0.z;
        let use_angle = sp.p0.w > 0.5;
        let sa = sp.p1.x;
        let ca = sp.p1.y;
        let cyan_red_balance = sp.p1.z;
        let max_shift = amount * 0.012 * op;
        let r_scale = 1.0 + cyan_red_balance * 0.4;
        let b_scale = 1.0 - cyan_red_balance * 0.4;
        let dx = creative_uv.x - 0.5;
        let dy = creative_uv.y - 0.5;
        let r = sqrt(dx * dx + dy * dy) * 1.41421356237;
        let fall = (1.0 - radial_falloff) + radial_falloff * r * r;
        let dir = select(vec2<f32>(dx, dy), vec2<f32>(ca * 0.5, sa * 0.5), use_angle);
        let shift = max_shift * fall * m;
        if shift <= 1e-6 {
            return cur;
        }
        let tex_dir = dir * crop_zw;
        let r_uv = clamp(uv + tex_dir * (shift * r_scale), vec2<f32>(0.0), vec2<f32>(1.0));
        let b_uv = clamp(uv - tex_dir * (shift * b_scale), vec2<f32>(0.0), vec2<f32>(1.0));
        let r_ch = textureSampleLevel(src_tex, linear_sampler, r_uv, 0.0).r;
        let b_ch = textureSampleLevel(src_tex, linear_sampler, b_uv, 0.0).b;
        return vec4<f32>(r_ch, px.g, b_ch, cur.a);
    }
    return cur;
}
