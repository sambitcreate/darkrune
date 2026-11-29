// Pass 2 — Pre-Tonemap Scene-Referred Linear Optical Stack & 5-Level Karis Spatial Pyramid.
// Mirrors `crates/core/src/creative_math.rs` (`build_spatial_pyramid_cpu`,
// `sample_pyramid_tent_blur`, and `evaluate_creative_pre_tonemap_cpu`) 1:1.

struct SpatialPassUniform {
    // [kind, flags, mask_tile_idx, luma_op]
    // kind:
    //   0 = extract_halation_bright
    //   1 = extract_bloom_bright
    //   2 = downsample (karis when flags bit 0 == 1)
    //   3 = apply_halation
    //   4 = apply_bloom
    //   5 = apply_lens_blur (linear_band when flags bit 0 == 1)
    //   6 = apply_chromatic_dispersion
    // flags:
    //   bit 0: karis (downsample) / linear_band (lens_blur)
    //   bit 1: mask_inverted
    //   bit 2: has_any_mask
    //   bit 3: has_spatial_mask
    //   bit 4: luma_mask_enabled
    //   bit 5: luma_mask_inverted
    //   bit 6: luma_mask_first
    header: vec4<u32>,
    // [dst_w, dst_h, src_w, src_h]
    dims: vec4<u32>,
    // [pyr1_w, pyr1_h, pyr2_w, pyr2_h]
    pyr_dims_a: vec4<f32>,
    // [pyr3_w, pyr3_h, pyr4_w, pyr4_h]
    pyr_dims_b: vec4<f32>,
    // LumaRange mask: [low, high, low_falloff, high_falloff]
    luma_mask: vec4<f32>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    _pad: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> sp: SpatialPassUniform;

@group(0) @binding(1)
var src_tex: texture_2d<f32>;

@group(0) @binding(2)
var linear_sampler: sampler;

@group(0) @binding(3)
var pyr1_tex: texture_2d<f32>;

@group(0) @binding(4)
var pyr2_tex: texture_2d<f32>;

@group(0) @binding(5)
var pyr3_tex: texture_2d<f32>;

@group(0) @binding(6)
var pyr4_tex: texture_2d<f32>;

@group(0) @binding(7)
var creative_mask_atlas: texture_2d<f32>;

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

fn luma709_lin(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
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

fn sample_creative_mask_tile(tile_idx: u32, uv: vec2<f32>) -> f32 {
    let col = f32(tile_idx % 4u);
    let row = f32(tile_idx / 4u);
    let local_u = (0.5 + clamp(uv.x, 0.0, 1.0) * 511.0) / 512.0;
    let local_v = (0.5 + clamp(uv.y, 0.0, 1.0) * 511.0) / 512.0;
    let atlas_uv = vec2<f32>((col + local_u) * 0.25, (row + local_v) * 0.25);
    return textureSampleLevel(creative_mask_atlas, linear_sampler, atlas_uv, 0.0).r;
}

fn eval_creative_mask(uv: vec2<f32>, luma_tone: f32) -> f32 {
    let flags = sp.header.y;
    let mask_inv = (flags & 2u) != 0u;
    let has_any = (flags & 4u) != 0u;
    if !has_any {
        return select(1.0, 0.0, mask_inv);
    }
    let has_spatial = (flags & 8u) != 0u;
    let luma_en = (flags & 16u) != 0u;
    let luma_inv = (flags & 32u) != 0u;
    let luma_first = (flags & 64u) != 0u;

    var m = 1.0;
    if has_spatial && !luma_en {
        m = sample_creative_mask_tile(sp.header.z, uv);
    } else if !has_spatial && luma_en {
        let lm = luma_range_mask(luma_tone, sp.luma_mask.x, sp.luma_mask.y, sp.luma_mask.z, sp.luma_mask.w);
        m = select(lm, 1.0 - lm, luma_inv);
    } else if has_spatial && luma_en {
        let sm = sample_creative_mask_tile(sp.header.z, uv);
        let lm_raw = luma_range_mask(luma_tone, sp.luma_mask.x, sp.luma_mask.y, sp.luma_mask.z, sp.luma_mask.w);
        let lm = select(lm_raw, 1.0 - lm_raw, luma_inv);
        if luma_first {
            m = combine_mask_op(lm, sm, sp.header.w);
        } else {
            m = combine_mask_op(sm, lm, sp.header.w);
        }
    }
    if mask_inv {
        m = 1.0 - m;
    }
    return clamp(m, 0.0, 1.0);
}

// ── Layout A Entry Points (sp + src_tex only) ───────────────────────────────

@fragment
fn fs_extract_bright(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(src_tex, 0));
    let coord = clamp(vec2<i32>(floor(in.pos.xy)), vec2<i32>(0), dims - vec2<i32>(1));
    let px = textureLoad(src_tex, coord, 0).rgb;
    let y = luma709_lin(px);

    if sp.header.x == 0u {
        // Halation bright extraction
        let thresh = max(sp.p0.x, 0.1);
        let red_shift = sp.p0.y;
        let knee = thresh * 0.25;
        let soft = clamp((y - thresh + knee) / max(2.0 * knee, 1e-4), 0.0, 1.0);
        let excess = max(y - thresh, 0.0) + soft * soft * knee * 0.5;
        if excess > 1e-5 {
            let scale = excess / max(y, 1e-4);
            return vec4<f32>(
                px.r * scale * (1.0 + 0.8 * red_shift),
                px.g * scale * (0.45 + 0.35 * (1.0 - red_shift)),
                px.b * scale * 0.15,
                1.0,
            );
        }
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    // Bloom bright extraction (kind == 1u)
    let thresh = max(sp.p0.x, 0.05);
    let knee = thresh * 0.35;
    let soft = clamp((y - thresh + knee) / max(2.0 * knee, 1e-4), 0.0, 1.0);
    let excess = max(y - thresh, 0.0) + soft * soft * knee * 0.5;
    if excess > 1e-5 {
        let scale = excess / max(y, 1e-4);
        return vec4<f32>(px * scale, 1.0);
    }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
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
            let c = textureLoad(src_tex, c_coord, 0).rgb;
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
    let w0 = clamp(1.0 - abs(r - 0.25) * 0.6, 0.15, 1.0);
    let w1 = 0.5 + 0.5 * min(r * 1.1, 1.0);
    let w2 = clamp(r * 0.85, 0.05, 1.0);
    let w3 = clamp((r - 0.2) * 0.95, 0.0, 1.0);

    var sum = vec3<f32>(0.0);
    var w_tot = 0.0;
    if w0 > 1e-4 {
        sum += sample_tent_level(pyr1_tex, uv, sp.pyr_dims_a.xy) * w0;
        w_tot += w0;
    }
    if w1 > 1e-4 {
        sum += sample_tent_level(pyr2_tex, uv, sp.pyr_dims_a.zw) * w1;
        w_tot += w1;
    }
    if w2 > 1e-4 {
        sum += sample_tent_level(pyr3_tex, uv, sp.pyr_dims_b.xy) * w2;
        w_tot += w2;
    }
    if w3 > 1e-4 {
        sum += sample_tent_level(pyr4_tex, uv, sp.pyr_dims_b.zw) * w3;
        w_tot += w3;
    }
    return select(vec3<f32>(0.0), sum / max(w_tot, 1e-6), w_tot > 1e-6);
}

@fragment
fn fs_apply_optics(in: VsOut) -> @location(0) vec4<f32> {
    let dims = vec2<i32>(textureDimensions(src_tex, 0));
    let coord = clamp(vec2<i32>(floor(in.pos.xy)), vec2<i32>(0), dims - vec2<i32>(1));
    let cur = textureLoad(src_tex, coord, 0);
    let px = cur.rgb;
    let uv = in.uv;
    let y_lin = luma709_lin(px);
    let luma_tone = linear_to_srgb_ch(min(y_lin, 1.0));
    let m = eval_creative_mask(uv, luma_tone);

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
        let aspect = f32(max(sp.dims.x, 1u)) / f32(max(sp.dims.y, 1u));
        let dx = (uv.x - fcx) * aspect;
        let dy = uv.y - fcy;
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
        let dx = uv.x - 0.5;
        let dy = uv.y - 0.5;
        let r = sqrt(dx * dx + dy * dy) * 1.41421356237;
        let fall = (1.0 - radial_falloff) + radial_falloff * r * r;
        let dir = select(vec2<f32>(dx, dy), vec2<f32>(ca * 0.5, sa * 0.5), use_angle);
        let shift = max_shift * fall * m;
        if shift <= 1e-6 {
            return cur;
        }
        let r_uv = clamp(uv + dir * (shift * r_scale), vec2<f32>(0.0), vec2<f32>(1.0));
        let b_uv = clamp(uv - dir * (shift * b_scale), vec2<f32>(0.0), vec2<f32>(1.0));
        let r_ch = textureSampleLevel(src_tex, linear_sampler, r_uv, 0.0).r;
        let b_ch = textureSampleLevel(src_tex, linear_sampler, b_uv, 0.0).b;
        return vec4<f32>(r_ch, px.g, b_ch, cur.a);
    }
    return cur;
}
