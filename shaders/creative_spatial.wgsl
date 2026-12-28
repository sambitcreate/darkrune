// Pass 2 — Pre-Tonemap Scene-Referred Linear Optics (halation, bloom, lens blur, dispersion).
// Mirrors `crates/core/src/creative_math.rs` (`SpatialPyramidSpec`, `reduce_to_level0`,
// `downsample_level`, `collapse_glow`, `extract_glow`, `sample_pyramid_blur`,
// `PreparedPreCreativeLayer`) 1:1.
//
// Glow layers: extract → 6 × downsample → 6 × additive upsample → apply (4 bilinear taps).
// Lens blur:   copy    → 4 × downsample → apply (at most 8 bilinear taps, 0 in focus).

const PYRAMID_LEVEL_SIGMA: f32 = 0.75;
const GLOW_MAX_EXCESS: f32 = 16.0;
const GLOW_HALF_LUMA: f32 = 0.4;

struct SpatialPassUniform {
    // [kind, flags, mask_tile_idx, _unused]
    // kind:
    //   0 = extract_glow into level 0 (halation & bloom)
    //   1 = linear copy into level 0 (lens blur)
    //   3 = apply_glow (halation & bloom)
    //   5 = apply_lens_blur (linear_band when flags bit 0 == 1)
    //   6 = apply_chromatic_dispersion
    // flags:
    //   bit 0 (1u):   linear_band (lens_blur) / fixed_dir (dispersion)
    //   bit 1 (2u):   mask_inverted
    //   bit 2 (4u):   has_any_mask
    //   bit 3 (8u):   has_spatial_mask
    //   bit 7 (128u): has_blend_if
    header: vec4<u32>,
    // [dst_w, dst_h, _unused, _unused]
    dims: vec4<u32>,
    // Active crop rect inside HDR frame: [cx, cy, cw, ch] ([0, 0, 1, 1] outside crop tool mode)
    crop_rect: vec4<f32>,
    // BlendIfRange: [black_lo, black_hi, white_lo, white_hi]
    blend_if: vec4<f32>,
    // Ordered mask chain (up to 4 items): each u32 packs kind (0..2) | (op << 2) | (inverted << 4)
    mask_ops: vec4<u32>,
    // Per-item LumaRange parameters [low, high, low_falloff, high_falloff]
    luma_masks: array<vec4<f32>, 4>,
    // Glow:       p0 = [threshold, knee_ratio, contrast_preserve, _], p1 = extract tint, p2 = gain
    // Upsample:   p0.x = source scale
    // Lens blur:  p0 = [max_sigma, focus_x, focus_y, focus_radius], p1 = [feather, sin, cos, texel_ref]
    // Dispersion: p0 = [max_shift, radial_falloff, r_scale, b_scale], p1.xy = fixed direction
    p0: vec4<f32>,
    p1: vec4<f32>,
    p2: vec4<f32>,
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

// ── Layout A Entry Points (sp + src_tex + sampler) ──────────────────────────

// Bright-pass colour of a linear pixel. Luminance above 0.5 is expanded by up to one stop so
// highlights clipped at 1.0 (every JPEG) still clear the default threshold.
fn extract_glow(px: vec3<f32>) -> vec3<f32> {
    let y = luma709_lin(px);
    let e = y + smoothstep(0.5, 1.0, y);
    let threshold = sp.p0.x;
    let knee = threshold * sp.p0.y;
    let soft = clamp((e - threshold + knee) / max(2.0 * knee, 1e-4), 0.0, 1.0);
    let excess = min(select(soft * soft * knee, e - threshold, e >= threshold + knee), GLOW_MAX_EXCESS);
    return px * (excess / max(y, 1e-4)) * sp.p1.xyz;
}

// Exact-area box reduction into level 0, then the bright pass: averaging first makes the
// threshold independent of the HDR target size.
@fragment
fn fs_extract_bright(in: VsOut) -> @location(0) vec4<f32> {
    let src_dims = vec2<i32>(textureDimensions(src_tex, 0));
    let dst_dims = vec2<i32>(sp.dims.xy);
    let d = clamp(vec2<i32>(floor(in.pos.xy)), vec2<i32>(0), dst_dims - vec2<i32>(1));

    // Source texel `j` spans `[j*dst, (j+1)*dst)`, destination `i` spans `[i*src, (i+1)*src)`.
    let lo = d * src_dims;
    let hi = lo + src_dims;
    let s0 = lo / dst_dims;
    let s1 = (hi - vec2<i32>(1)) / dst_dims;
    var sum = vec3<f32>(0.0);
    for (var sy = s0.y; sy <= s1.y; sy = sy + 1) {
        let ky = f32(min(hi.y, (sy + 1) * dst_dims.y) - max(lo.y, sy * dst_dims.y)) / f32(src_dims.y);
        for (var sx = s0.x; sx <= s1.x; sx = sx + 1) {
            let kx = f32(min(hi.x, (sx + 1) * dst_dims.x) - max(lo.x, sx * dst_dims.x)) / f32(src_dims.x);
            sum += sanitize_hdr(textureLoad(src_tex, vec2<i32>(sx, sy), 0).rgb) * (kx * ky);
        }
    }
    if sp.header.x == 0u {
        sum = extract_glow(sum);
    }
    return vec4<f32>(sum, 1.0);
}

// Four bilinear taps: the binomial [1 3 3 1] kernel at a 2:1 ratio, a plain copy at 1:1.
@fragment
fn fs_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let dst = vec2<f32>(sp.dims.xy);
    let ratio = vec2<f32>(textureDimensions(src_tex, 0)) / dst;
    let o = 0.375 * sqrt(max(ratio * ratio - vec2<f32>(1.0), vec2<f32>(0.0)) / 3.0) / dst;
    let uv = floor(in.pos.xy) / dst + 0.5 / dst;
    let c = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-o.x, -o.y), 0.0).rgb
        + textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(o.x, -o.y), 0.0).rgb
        + textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-o.x, o.y), 0.0).rgb
        + textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(o.x, o.y), 0.0).rgb;
    return vec4<f32>(c * 0.25, 1.0);
}

// Cubic B-spline: C2-smooth, so coarse levels never show their texels. Sixteen texel loads
// rather than four bilinear taps, because the sampler's 8-bit weights drift from the CPU export.
fn sample_bspline(tex: texture_2d<f32>, uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(tex, 0));
    let hi = vec2<i32>(size) - vec2<i32>(1);
    let p = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * size - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let g = vec2<f32>(1.0) - f;
    let w = array<vec2<f32>, 4>(
        g * g * g / 6.0,
        (vec2<f32>(4.0) - 6.0 * f * f + 3.0 * f * f * f) / 6.0,
        (vec2<f32>(4.0) - 6.0 * g * g + 3.0 * g * g * g) / 6.0,
        f * f * f / 6.0,
    );
    let i = vec2<i32>(base) - vec2<i32>(1);
    var sum = vec3<f32>(0.0);
    for (var y = 0; y < 4; y = y + 1) {
        for (var x = 0; x < 4; x = x + 1) {
            let c = clamp(i + vec2<i32>(x, y), vec2<i32>(0), hi);
            sum += textureLoad(tex, c, 0).rgb * (w[x].x * w[y].y);
        }
    }
    return sum;
}

// Adds the next coarser level into the bound one (blend state: src + dst * level_weight).
@fragment
fn fs_upsample(in: VsOut) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(floor(in.pos.xy));
    var c: vec3<f32>;
    if all(textureDimensions(src_tex, 0) == sp.dims.xy) {
        c = textureLoad(src_tex, coord, 0).rgb;
    } else {
        c = sample_bspline(src_tex, (vec2<f32>(coord) + vec2<f32>(0.5)) / vec2<f32>(sp.dims.xy));
    }
    return vec4<f32>(c * sp.p0.x, 1.0);
}

// ── Layout B Entry Point (Apply Pre-Tonemap Optical Layer) ──────────────────

fn sample_level(level: u32, uv: vec2<f32>) -> vec3<f32> {
    switch level {
        case 0u: { return sample_bspline(pyr0_tex, uv); }
        case 1u: { return sample_bspline(pyr1_tex, uv); }
        case 2u: { return sample_bspline(pyr2_tex, uv); }
        case 3u: { return sample_bspline(pyr3_tex, uv); }
        default: { return sample_bspline(pyr4_tex, uv); }
    }
}

// Gaussian-like blur of standard deviation `sigma` (reference pixels), continuous from the
// untouched `sharp` pixel; variances interpolate linearly between levels.
fn sample_pyramid_blur(sharp: vec3<f32>, uv: vec2<f32>, sigma: f32) -> vec3<f32> {
    let q = sigma / PYRAMID_LEVEL_SIGMA;
    let finest = max(sp.p1.w, 1.0);
    if q <= finest {
        let t = q / finest;
        return mix(sharp, sample_level(0u, uv), t * t);
    }
    var k = 0u;
    if q >= 8.0 {
        k = 3u;
    } else if q >= 4.0 {
        k = 2u;
    } else if q >= 2.0 {
        k = 1u;
    }
    let lo = max(f32(1u << k), finest);
    let hi = f32(2u << k);
    let t = clamp((q * q - lo * lo) / (hi * hi - lo * lo), 0.0, 1.0);
    return mix(sample_level(k, uv), sample_level(k + 1u, uv), t);
}

// Full-precision bilinear fetch: sampler hardware keeps only 8 fractional bits, which shows on
// the hard, dark-to-bright edges that dispersion pulls apart.
fn load_src_bilinear(uv: vec2<f32>, dims: vec2<i32>) -> vec3<f32> {
    let hi = dims - vec2<i32>(1);
    let p = clamp(uv * vec2<f32>(dims) - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(hi));
    let i = vec2<i32>(floor(p));
    let j = min(i + vec2<i32>(1), hi);
    let t = p - vec2<f32>(i);
    let top = mix(textureLoad(src_tex, i, 0).rgb, textureLoad(src_tex, vec2<i32>(j.x, i.y), 0).rgb, t.x);
    let bot = mix(textureLoad(src_tex, vec2<i32>(i.x, j.y), 0).rgb, textureLoad(src_tex, j, 0).rgb, t.x);
    return mix(top, bot, t.y);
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
        // Halation & bloom: scattered light lands only where the surroundings glow more than the
        // pixel itself, so bright surfaces and overall exposure stay put (mirrors `add_glow`).
        if m <= 1e-5 {
            return cur;
        }
        var glow: vec3<f32>;
        if all(vec2<i32>(textureDimensions(pyr0_tex, 0)) == dims) {
            glow = textureLoad(pyr0_tex, coord, 0).rgb;
        } else {
            glow = sample_bspline(pyr0_tex, uv);
        }
        let shadow_guard = 1.0 - sp.p0.z * (1.0 - clamp(y_lin * 4.0, 0.0, 1.0));
        let d = max(glow - extract_glow(px), vec3<f32>(0.0));
        let r = y_lin / GLOW_HALF_LUMA;
        let fade = 1.0 / (1.0 + r * r);
        let add = d * d / (d + vec3<f32>(0.03)) * sp.p2.xyz * (m * shadow_guard * fade);
        return vec4<f32>(px + add, cur.a);
    } else if kind == 5u {
        // LensBlur: the blur radius (not a crossfade) grows with distance from the focus zone
        let aspect = (f32(dims.x) * crop_zw.x) / max(f32(dims.y) * crop_zw.y, 1.0);
        let dx = (creative_uv.x - sp.p0.y) * aspect;
        let dy = creative_uv.y - sp.p0.z;
        let linear_band = (sp.header.y & 1u) != 0u;
        let dist = select(sqrt(dx * dx + dy * dy), abs(dx * sp.p1.y + dy * sp.p1.z), linear_band);
        let coc = clamp((dist - sp.p0.w) / sp.p1.x, 0.0, 1.0);
        let sigma = coc * coc * (3.0 - 2.0 * coc) * sp.p0.x * m;
        if sigma <= 1e-3 {
            return cur;
        }
        return vec4<f32>(sample_pyramid_blur(px, uv, sigma), cur.a);
    } else if kind == 6u {
        // ChromaticDispersion
        let d = creative_uv - vec2<f32>(0.5);
        let fall = (1.0 - sp.p0.y) + sp.p0.y * dot(d, d) * 2.0;
        let dir = select(d, sp.p1.xy, (sp.header.y & 1u) != 0u);
        let shift = sp.p0.x * fall * m;
        if shift <= 1e-6 {
            return cur;
        }
        let tex_dir = dir * crop_zw * shift;
        let r_uv = clamp(uv + tex_dir * sp.p0.z, vec2<f32>(0.0), vec2<f32>(1.0));
        let b_uv = clamp(uv - tex_dir * sp.p0.w, vec2<f32>(0.0), vec2<f32>(1.0));
        let r_ch = load_src_bilinear(r_uv, dims).r;
        let b_ch = load_src_bilinear(b_uv, dims).b;
        return vec4<f32>(r_ch, px.g, b_ch, cur.a);
    }
    return cur;
}
