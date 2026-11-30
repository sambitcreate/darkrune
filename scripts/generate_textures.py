#!/usr/bin/env python3
"""Deterministic, zero-dependency procedural generator for 14 seamless 512x512 R8 analog textures.

All textures are 100% original, MIT-licensed, mathematically seamless on the 512x512 torus
(periodic 2D spectral synthesis + periodic domain warping + toroidal stroke splatting), and
encoded as 8-bit grayscale (color_type=0, L / R8Unorm) PNGs with adaptive per-row filtering.

Usage:
    python3 scripts/generate_textures.py
    python3 scripts/generate_textures.py --verify-only
    python3 scripts/generate_textures.py --workers 4
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import multiprocessing as mp
import os
import struct
import sys
import time
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

TILE_SIZE = 512
MAX_TOTAL_BYTES = int(3.5 * 1024 * 1024)  # 3.5 MiB hard budget


# ---------------------------------------------------------------------------
# Deterministic cross-version PRNG (SplitMix64 + Box-Muller Gaussian)
# ---------------------------------------------------------------------------

class DeterministicRng:
    """Bit-exact SplitMix64 PRNG (independent of Python stdlib random changes)."""

    __slots__ = ("_state", "_spare")

    def __init__(self, seed: int) -> None:
        self._state = seed & 0xFFFFFFFFFFFFFFFF
        self._spare: float | None = None

    def next_u64(self) -> int:
        self._state = (self._state + 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
        z = self._state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & 0xFFFFFFFFFFFFFFFF
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & 0xFFFFFFFFFFFFFFFF
        return z ^ (z >> 31)

    def uniform(self) -> float:
        # 53-bit IEEE-754 float in [0, 1)
        return (self.next_u64() >> 11) * (1.0 / 9007199254740992.0)

    def range(self, lo: float, hi: float) -> float:
        return lo + (hi - lo) * self.uniform()

    def gauss(self) -> float:
        if self._spare is not None:
            val = self._spare
            self._spare = None
            return val
        while True:
            u1 = self.uniform()
            if u1 > 1e-15:
                break
        u2 = self.uniform()
        r = math.sqrt(-2.0 * math.log(u1))
        theta = 2.0 * math.pi * u2
        self._spare = r * math.sin(theta)
        return r * math.cos(theta)


def seed_for_texture(texture_id: str) -> int:
    digest = hashlib.sha256(f"rune-darkroom:texture:v1:{texture_id}".encode("utf-8")).digest()
    return int.from_bytes(digest[:8], "little")


# ---------------------------------------------------------------------------
# Radix-2 2D Inverse FFT (exact periodic synthesis on the N x N torus)
# ---------------------------------------------------------------------------

def _make_ifft_plan(n: int) -> tuple[list[int], list[tuple[int, int, list[complex]]]]:
    bits = n.bit_length() - 1
    rev = [0] * n
    for i in range(n):
        r = 0
        x = i
        for _ in range(bits):
            r = (r << 1) | (x & 1)
            x >>= 1
        rev[i] = r
    stages: list[tuple[int, int, list[complex]]] = []
    size = 2
    while size <= n:
        half = size >> 1
        ang = 2.0 * math.pi / size
        tw = [complex(math.cos(ang * k), math.sin(ang * k)) for k in range(half)]
        stages.append((size, half, tw))
        size <<= 1
    return rev, stages


_FFT_REV, _FFT_STAGES = _make_ifft_plan(TILE_SIZE)
_FREQS = [k if k <= TILE_SIZE // 2 else k - TILE_SIZE for k in range(TILE_SIZE)]


def _ifft1d(a: list[complex]) -> list[complex]:
    n = TILE_SIZE
    rev = _FFT_REV
    out = [a[rev[i]] for i in range(n)]
    for size, half, tw in _FFT_STAGES:
        for start in range(0, n, size):
            for k in range(half):
                u = out[start + k]
                v = out[start + k + half] * tw[k]
                out[start + k] = u + v
                out[start + k + half] = u - v
    return out


def normalize_field(field: list[float]) -> list[float]:
    n = len(field)
    mean = sum(field) / n
    centered = [v - mean for v in field]
    var = sum(v * v for v in centered) / n
    inv_std = 1.0 / math.sqrt(var) if var > 1e-18 else 1.0
    return [v * inv_std for v in centered]


def spectral_pair(
    rng: DeterministicRng,
    weight_fn: Callable[[int, int], float],
) -> tuple[list[float], list[float]]:
    """Synthesize two independent, normalized, 100% periodic 2D Gaussian random fields.

    For any symmetric real spectrum S(fx, fy) = S(-fx, -fy), the real and imaginary
    parts of IFFT2(sqrt(S) * (N(0,1) + i*N(0,1))) are independent real periodic fields
    with exact power spectrum S(fx, fy).
    """
    n = TILE_SIZE
    freqs = _FREQS
    gauss = rng.gauss

    rows_ifft: list[list[complex]] = []
    for ky in range(n):
        fy = freqs[ky]
        row = [0j] * n
        any_nz = False
        for kx in range(n):
            fx = freqs[kx]
            if fx == 0 and fy == 0:
                continue
            w = weight_fn(fx, fy)
            if w > 0.0:
                row[kx] = complex(w * gauss(), w * gauss())
                any_nz = True
        rows_ifft.append(_ifft1d(row) if any_nz else row)

    re_flat = [0.0] * (n * n)
    im_flat = [0.0] * (n * n)
    for x in range(n):
        col = [rows_ifft[y][x] for y in range(n)]
        col_out = _ifft1d(col)
        for y in range(n):
            c = col_out[y]
            idx = y * n + x
            re_flat[idx] = c.real
            im_flat[idx] = c.imag

    return normalize_field(re_flat), normalize_field(im_flat)


def spectral_single(
    rng: DeterministicRng,
    weight_fn: Callable[[int, int], float],
) -> list[float]:
    a, _ = spectral_pair(rng, weight_fn)
    return a


# ---------------------------------------------------------------------------
# Periodic spatial operators (toroidal warping, strokes, flecks, calibration)
# ---------------------------------------------------------------------------

def warp_periodic(
    field: list[float],
    dx: list[float],
    dy: list[float],
    amp_x: float,
    amp_y: float,
) -> list[float]:
    """Bilinearly sample `field` at (x + amp_x*dx, y + amp_y*dy) mod N (exact wrap)."""
    n = TILE_SIZE
    mask = n - 1
    out = [0.0] * (n * n)
    floor = math.floor
    for y in range(n):
        row_off = y * n
        for x in range(n):
            idx = row_off + x
            sx = x + amp_x * dx[idx]
            sy = y + amp_y * dy[idx]
            x0 = floor(sx)
            y0 = floor(sy)
            fx = sx - x0
            fy = sy - y0
            ix0 = x0 & mask
            iy0 = y0 & mask
            ix1 = (ix0 + 1) & mask
            iy1 = (iy0 + 1) & mask
            r0 = iy0 * n
            r1 = iy1 * n
            v00 = field[r0 + ix0]
            v10 = field[r0 + ix1]
            v01 = field[r1 + ix0]
            v11 = field[r1 + ix1]
            top = v00 + (v10 - v00) * fx
            bot = v01 + (v11 - v01) * fx
            out[idx] = top + (bot - top) * fy
    return normalize_field(out)


def add_periodic_fibers(
    buf: list[float],
    rng: DeterministicRng,
    count: int,
    len_range: tuple[float, float],
    angle_center: float,
    angle_spread: float,
    width_range: tuple[float, float],
    amp_range: tuple[float, float],
    curve_amp: float = 0.015,
    signed: bool = True,
) -> None:
    """Splat soft anti-aliased tapered fibers/scratches wrapping toroidally across N x N."""
    n = TILE_SIZE
    mask = n - 1
    cos = math.cos
    sin = math.sin
    exp = math.exp
    floor = math.floor

    for _ in range(count):
        x = rng.uniform() * n
        y = rng.uniform() * n
        length = rng.range(len_range[0], len_range[1])
        angle = angle_center + rng.gauss() * angle_spread
        width = rng.range(width_range[0], width_range[1])
        amp = rng.range(amp_range[0], amp_range[1])
        if signed and rng.uniform() < 0.48:
            amp = -amp
        curvature = rng.gauss() * curve_amp
        steps = max(4, int(length * 1.4))
        ds = length / steps
        inv_2w2 = 1.0 / (2.0 * width * width)
        rad = max(1, int(math.ceil(width * 2.4)))

        for s in range(steps):
            t = s / steps
            # Smooth Hann-like taper at both ends
            taper = sin(math.pi * t)
            if taper < 1e-4:
                continue
            w_amp = amp * (taper ** 0.7)
            cx = x % n
            cy = y % n
            ix_c = floor(cx)
            iy_c = floor(cy)
            for oy in range(-rad, rad + 1):
                py = (iy_c + oy) & mask
                dy_p = (iy_c + oy + 0.5) - cy
                dy2 = dy_p * dy_p
                row_off = py * n
                for ox in range(-rad, rad + 1):
                    dx_p = (ix_c + ox + 0.5) - cx
                    d2 = dx_p * dx_p + dy2
                    g = exp(-d2 * inv_2w2)
                    if g > 0.01:
                        px = (ix_c + ox) & mask
                        buf[row_off + px] += w_amp * g
            angle += curvature * ds
            x += cos(angle) * ds
            y += sin(angle) * ds


def add_periodic_flecks(
    buf: list[float],
    rng: DeterministicRng,
    count: int,
    radius_range: tuple[float, float],
    amp_range: tuple[float, float],
    power: float = 1.0,
    signed_prob: float = 0.0,
) -> None:
    """Splat soft periodic micro-flecks / dust / toner specks wrapping across N x N."""
    n = TILE_SIZE
    mask = n - 1
    exp = math.exp
    floor = math.floor

    for _ in range(count):
        cx = rng.uniform() * n
        cy = rng.uniform() * n
        radius = rng.range(radius_range[0], radius_range[1])
        u = rng.uniform() ** power
        amp = amp_range[0] + (amp_range[1] - amp_range[0]) * u
        if signed_prob > 0.0 and rng.uniform() < signed_prob:
            amp = -amp
        aspect = rng.range(0.6, 1.6)
        rx = radius * aspect
        ry = radius / aspect
        rad_x = max(1, int(math.ceil(rx * 2.5)))
        rad_y = max(1, int(math.ceil(ry * 2.5)))
        inv_2rx2 = 1.0 / (2.0 * rx * rx)
        inv_2ry2 = 1.0 / (2.0 * ry * ry)
        ix_c = floor(cx)
        iy_c = floor(cy)

        for oy in range(-rad_y, rad_y + 1):
            py = (iy_c + oy) & mask
            dy_p = (iy_c + oy + 0.5) - cy
            ey = dy_p * dy_p * inv_2ry2
            row_off = py * n
            for ox in range(-rad_x, rad_x + 1):
                dx_p = (ix_c + ox + 0.5) - cx
                g = exp(-(dx_p * dx_p * inv_2rx2 + ey))
                if g > 0.01:
                    px = (ix_c + ox) & mask
                    buf[row_off + px] += amp * g


def calibrate_to_u8(
    field: list[float],
    target_mean: float,
    target_std: float,
) -> bytes:
    """Monotonically calibrate float field -> uint8 hitting exact (target_mean, target_std)."""
    z = normalize_field(field)
    n = len(z)
    scale = target_std
    offset = target_mean

    # Iterative fixed-point refinement accounting for [0, 255] clamping
    for _ in range(28):
        s1 = 0.0
        s2 = 0.0
        for v in z:
            y = offset + scale * v
            if y <= 0.0:
                y = 0.0
            elif y >= 255.0:
                y = 255.0
            s1 += y
            s2 += y * y
        cur_mean = s1 / n
        cur_var = max(s2 / n - cur_mean * cur_mean, 1e-12)
        cur_std = math.sqrt(cur_var)
        err_m = target_mean - cur_mean
        err_s = target_std / cur_std
        if abs(err_m) < 0.02 and abs(cur_std - target_std) < 0.02:
            break
        # Damped multiplicative scale + additive offset update
        scale *= 1.0 + 0.75 * (err_s - 1.0)
        offset += 0.85 * err_m

    out = bytearray(n)
    for i, v in enumerate(z):
        y = offset + scale * v
        if y <= 0.0:
            out[i] = 0
        elif y >= 255.0:
            out[i] = 255
        else:
            out[i] = int(y + 0.5)
    return bytes(out)


# ---------------------------------------------------------------------------
# 14 Texture Generators (exact contract with core-creative)
# ---------------------------------------------------------------------------

def gen_paper_cotton_rag(rng: DeterministicRng) -> bytes:
    """1. Bright textured cotton rag paper (mean ~180, std ~26, subtle horizontal anisotropy)."""
    # Smooth warp fields
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 4.0) ** 1.15)) if (fx * fx + fy * fy) <= 225 else 0.0,
    )
    # Cotton pulp undulation + flocculation (slightly horizontal)
    pulp, _ = spectral_pair(
        rng,
        lambda fx, fy: (
            (1.0 / (((fx * 1.15) ** 2 + (fy * 0.82) ** 2 + 2.0) ** 0.88))
            * math.exp(-((fx * fx + fy * fy) / (52.0 ** 2)))
        ),
    )
    pulp = warp_periodic(pulp, wx, wy, 5.5, 4.0)

    # Horizontal cotton fibers (mid-to-high frequency, anisotropic)
    fibers, _ = spectral_pair(
        rng,
        lambda fx, fy: (
            math.exp(-((fx / 36.0) ** 2))
            * (1.0 - math.exp(-((fy / 14.0) ** 2)))
            * math.exp(-((fy / 115.0) ** 2))
            / (((fx * 1.6) ** 2 + (fy * 0.65) ** 2 + 12.0) ** 0.35)
        ),
    )
    fibers = warp_periodic(fibers, wx, wy, 2.8, 1.8)

    # Crisp cold-press paper tooth
    tooth = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-(((fx * 1.1) ** 2 + (fy * 0.9) ** 2) / (32.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (175.0 ** 2)))
        ),
    )

    # Embedded subtle organic cotton lint strands
    lint = [0.0] * (TILE_SIZE * TILE_SIZE)
    add_periodic_fibers(
        lint,
        rng,
        count=170,
        len_range=(16.0, 58.0),
        angle_center=0.0,
        angle_spread=0.35,
        width_range=(0.8, 1.6),
        amp_range=(0.4, 1.0),
        curve_amp=0.025,
        signed=True,
    )
    lint = normalize_field(lint)

    combined = [
        0.44 * pulp[i] + 0.30 * fibers[i] + 0.27 * tooth[i] + 0.11 * lint[i]
        for i in range(TILE_SIZE * TILE_SIZE)
    ]
    # Subtle paper-dimple asymmetry (soft valleys, slightly broader bright crowns)
    shaped = [v - 0.055 * (v * v - 1.0) for v in normalize_field(combined)]
    return calibrate_to_u8(shaped, target_mean=180.0, target_std=26.0)


def gen_paper_baryta_tooth(rng: DeterministicRng) -> bytes:
    """2. Midtone silver-gelatin baryta paper (mean ~102, std ~14, gentle horiz fiber + fine tooth)."""
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 5.0) ** 1.15)) if (fx * fx + fy * fy) <= 256 else 0.0,
    )
    # Gentle baryta satin coating undulation
    coating = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 / (((fx * 1.1) ** 2 + (fy * 0.9) ** 2 + 5.0) ** 0.95))
            * math.exp(-((fx * fx + fy * fy) / (42.0 ** 2)))
        ),
    )
    coating = warp_periodic(coating, wx, wy, 3.5, 2.5)

    # Gentle horizontal machine-direction fiber
    horiz = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fx / 44.0) ** 2))
            * (1.0 - math.exp(-((fy / 12.0) ** 2)))
            * math.exp(-((fy / 110.0) ** 2))
        ),
    )

    # Fine baryta eggshell micro-tooth
    tooth = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (44.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (190.0 ** 2)))
        ),
    )

    combined = [
        0.34 * coating[i] + 0.31 * horiz[i] + 0.38 * tooth[i]
        for i in range(TILE_SIZE * TILE_SIZE)
    ]
    return calibrate_to_u8(combined, target_mean=102.0, target_std=14.0)


def gen_paper_mottled_pulp(rng: DeterministicRng) -> bytes:
    """3. Coarse handmade mottled pulp / darkroom wash clouds (mean ~100, std ~17)."""
    # Strong organic domain-warp pair for darkroom wash swirls
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 2.0) ** 1.25)) if (fx * fx + fy * fy) <= 144 else 0.0,
    )
    # Macro wash clouds
    clouds = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 / ((fx * fx + fy * fy + 0.8) ** 1.05))
            * math.exp(-((fx * fx + fy * fy) / (26.0 ** 2)))
        ),
    )
    clouds_w = warp_periodic(clouds, wx, wy, 15.0, 15.0)

    # Mid-scale mottled pulp clumps + subtle wash drying rings
    mid_a, mid_b = spectral_pair(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (6.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (48.0 ** 2)))
            / ((fx * fx + fy * fy + 4.0) ** 0.45)
        ),
    )
    mid_w = warp_periodic(mid_a, wx, wy, 6.5, 6.5)
    # Subtle ridged drying-edge filaments from mid_b
    rings = normalize_field([1.0 - abs(v) for v in mid_b])

    # Organic handmade paper tooth
    tooth = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (36.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (155.0 ** 2)))
        ),
    )

    combined = [
        0.54 * clouds_w[i]
        + 0.30 * mid_w[i]
        + 0.14 * rings[i]
        + 0.16 * tooth[i] * (1.0 + 0.18 * max(-1.5, min(1.5, clouds_w[i])))
        for i in range(TILE_SIZE * TILE_SIZE)
    ]
    return calibrate_to_u8(combined, target_mean=100.0, target_std=17.0)


def gen_paper_laid_vertical(rng: DeterministicRng) -> bytes:
    """4. Subtle vertically laid / roller-textured archival paper (mean ~34, std ~6)."""
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 3.0) ** 1.2)) if (fx * fx + fy * fy) <= 196 else 0.0,
    )
    # Strong vertical laid wire ribs & roller striations (broad in fx, very tight in fy)
    vert_ribs = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fy / 7.5) ** 2))
            * (1.0 - math.exp(-((fx / 10.0) ** 2)))
            * math.exp(-((fx / 150.0) ** 2))
            * (1.0 + 1.8 * math.exp(-(((abs(fx) - 64.0) / 8.0) ** 2))
               + 1.1 * math.exp(-(((abs(fx) - 128.0) / 10.0) ** 2)))
        ),
    )
    # Subtle organic warp so vertical ribs breathe like mould-made archival paper
    vert_ribs = warp_periodic(vert_ribs, wx, wy, 1.2, 4.0)

    # Fine vertical roller fiber streaks
    vert_fibers = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fy / 14.0) ** 2))
            * (1.0 - math.exp(-((fx / 24.0) ** 2)))
            * math.exp(-((fx / 185.0) ** 2))
        ),
    )

    # Subtle archival paper grain + very faint horizontal chain-line hint (8 cycles/512px)
    grain = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (36.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (180.0 ** 2)))
        ),
    )

    n = TILE_SIZE
    two_pi_8 = 2.0 * math.pi * 8.0 / n
    combined = [0.0] * (n * n)
    for y in range(n):
        chain = math.cos(two_pi_8 * y)
        row_off = y * n
        for x in range(n):
            i = row_off + x
            combined[i] = 0.52 * vert_ribs[i] + 0.32 * vert_fibers[i] + 0.20 * grain[i] + 0.06 * chain
    return calibrate_to_u8(combined, target_mean=34.0, target_std=6.0)


def gen_fiber_brushed_horizontal(rng: DeterministicRng) -> bytes:
    """5. Brushed horizontal organic paper/scanner fibers (mean ~38, std ~8)."""
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 4.0) ** 1.2)) if (fx * fx + fy * fy) <= 196 else 0.0,
    )
    # Strong horizontal streak autocorrelation (tight in fx, broad in fy)
    streaks = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fx / 6.5) ** 2))
            * (1.0 - math.exp(-((fy / 6.0) ** 2)))
            * math.exp(-((fy / 165.0) ** 2))
            / ((fy * fy + 16.0) ** 0.30)
        ),
    )
    streaks = warp_periodic(streaks, wx, wy, 5.0, 1.0)

    # Medium organic brushed weave
    mid_brush = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fx / 18.0) ** 2))
            * (1.0 - math.exp(-((fy / 18.0) ** 2)))
            * math.exp(-((fy / 145.0) ** 2))
        ),
    )

    # Wrapped slender horizontal brushed fiber filaments (straight, subtly undulating)
    filaments = [0.0] * (TILE_SIZE * TILE_SIZE)
    add_periodic_fibers(
        filaments,
        rng,
        count=280,
        len_range=(65.0, 220.0),
        angle_center=0.0,
        angle_spread=0.018,
        width_range=(0.55, 1.25),
        amp_range=(0.35, 1.0),
        curve_amp=0.00035,
        signed=True,
    )
    filaments = normalize_field(filaments)

    # Subtle scanner-bed micro-grain
    grain = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (40.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (190.0 ** 2)))
        ),
    )

    combined = [
        0.52 * streaks[i] + 0.25 * mid_brush[i] + 0.24 * filaments[i] + 0.13 * grain[i]
        for i in range(TILE_SIZE * TILE_SIZE)
    ]
    return calibrate_to_u8(combined, target_mean=38.0, target_std=8.0)


def gen_fiber_ribbed_micro(rng: DeterministicRng) -> bytes:
    """6. Fine vertical micro-ribbing + sparse bright flecks (mean ~20, std ~10)."""
    # High-frequency vertical micro-ribs (vertical lines -> high fx, low fy)
    micro_ribs = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fy / 12.0) ** 2))
            * math.exp(-(((abs(fx) - 132.0) / 44.0) ** 2))
            * (1.0 + 1.4 * math.exp(-(((abs(fx) - 128.0) / 8.0) ** 2)))
        ),
    )
    # Slow organic modulation of rib strength
    mod = spectral_single(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 2.0) ** 1.15)) if (fx * fx + fy * fy) <= 144 else 0.0,
    )
    # Secondary fine vertical striations
    fine_vert = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fy / 8.0) ** 2))
            * (1.0 - math.exp(-((fx / 26.0) ** 2)))
            * math.exp(-((fx / 205.0) ** 2))
        ),
    )
    # Subtle fine dark-base texture grain
    micro_grain = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (50.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (210.0 ** 2)))
        ),
    )

    # Sparse crisp pinpoint bright flecks & tiny micro-fibers (natural darkroom dust/paper flecks)
    flecks = [0.0] * (TILE_SIZE * TILE_SIZE)
    add_periodic_flecks(
        flecks,
        rng,
        count=320,
        radius_range=(0.45, 1.15),
        amp_range=(0.5, 2.8),
        power=2.2,
        signed_prob=0.0,
    )
    add_periodic_fibers(
        flecks,
        rng,
        count=40,
        len_range=(4.0, 13.0),
        angle_center=math.pi * 0.5,
        angle_spread=0.35,
        width_range=(0.45, 0.75),
        amp_range=(0.5, 1.8),
        curve_amp=0.008,
        signed=False,
    )

    # Build strong crisp vertical micro-ribbing substrate + sparse bright flecks
    raw = [0.0] * (TILE_SIZE * TILE_SIZE)
    for i in range(TILE_SIZE * TILE_SIZE):
        rib = (
            0.70 * micro_ribs[i] * (1.0 + 0.22 * max(-1.5, min(1.5, mod[i])))
            + 0.38 * fine_vert[i]
            + 0.16 * micro_grain[i]
        )
        # Positive-skewed dark ribbed base + crisp pinpoint bright flecks
        base = 1.6 + 0.82 * rib
        raw[i] = max(0.0, base) + 1.05 * flecks[i]

    return calibrate_to_u8(raw, target_mean=20.0, target_std=10.0)


def gen_grain_fine_35mm(rng: DeterministicRng) -> bytes:
    """7. Clean classic fine isotropic 35mm dark-base film grain (mean ~20, std ~6)."""
    # Smooth isotropic 35mm silver-halide clump spectrum (~1.8-3.2px clumps)
    clumps = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (34.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (155.0 ** 2)))
        ),
    )
    # Gentle organic emulsion density breathing
    breath = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (6.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (28.0 ** 2)))
        ),
    )
    # Soft-damped tails -> zero harsh spikes
    raw = [
        math.tanh((clumps[i] * (1.0 + 0.08 * max(-1.5, min(1.5, breath[i]))) + 0.14 * breath[i]) / 2.75)
        for i in range(TILE_SIZE * TILE_SIZE)
    ]
    return calibrate_to_u8(raw, target_mean=20.0, target_std=6.0)


def gen_grain_high_iso(rng: DeterministicRng) -> bytes:
    """8. Crisp high-ISO color negative grain (mean ~42, std ~24, sharp Gaussian-like)."""
    # Crisp fine isotropic high-frequency grain + slight dye-cloud clumping
    fine = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (38.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (240.0 ** 2)))
        ),
    )
    clumps = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (18.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (95.0 ** 2)))
        ),
    )
    combined = [0.82 * fine[i] + 0.34 * clumps[i] for i in range(TILE_SIZE * TILE_SIZE)]
    return calibrate_to_u8(combined, target_mean=42.0, target_std=24.0)


def gen_grain_velvet_matte(rng: DeterministicRng) -> bytes:
    """9. Ultra-subtle dark matte film haze (mean ~23, std ~4, very fine velvety noise)."""
    velvet = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (50.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (185.0 ** 2)))
        ),
    )
    haze = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 / ((fx * fx + fy * fy + 4.0) ** 0.9))
            * math.exp(-((fx * fx + fy * fy) / (26.0 ** 2)))
        ),
    )
    raw = [math.tanh((0.76 * velvet[i] + 0.42 * haze[i]) / 2.6) for i in range(TILE_SIZE * TILE_SIZE)]
    return calibrate_to_u8(raw, target_mean=23.0, target_std=4.0)


def gen_grain_heavy_emulsion(rng: DeterministicRng) -> bytes:
    """10. Gritty coarse analog emulsion grain + subtle macro patina (mean ~60, std ~22)."""
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 2.5) ** 1.2)) if (fx * fx + fy * fy) <= 144 else 0.0,
    )
    # Soft macro darkroom patina blotches
    patina = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 / ((fx * fx + fy * fy + 1.5) ** 1.0))
            * math.exp(-((fx * fx + fy * fy) / (22.0 ** 2)))
        ),
    )
    patina = warp_periodic(patina, wx, wy, 10.0, 10.0)

    # Coarse gritty analog silver-halide emulsion clumps
    coarse_grain = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (30.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (165.0 ** 2)))
        ),
    )
    # Sharp micro-grit layer
    micro_grit = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (95.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (245.0 ** 2)))
        ),
    )

    raw = [0.0] * (TILE_SIZE * TILE_SIZE)
    for i in range(TILE_SIZE * TILE_SIZE):
        g = 0.68 * coarse_grain[i] + 0.46 * micro_grit[i]
        # Mild gritty bite
        g_bite = g + 0.09 * g * abs(g)
        raw[i] = 0.72 * g_bite + 0.46 * patina[i]
    return calibrate_to_u8(raw, target_mean=60.0, target_std=22.0)


def gen_grit_xerox_reticulation(rng: DeterministicRng) -> bytes:
    """11. Heavy darkroom reticulation / Xerox toner grit (mean ~44, std ~38, high kurtosis)."""
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 3.0) ** 1.1)) if (fx * fx + fy * fy) <= 225 else 0.0,
    )
    # Worm-like darkroom gelatin reticulation network
    retic = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (22.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (96.0 ** 2)))
        ),
    )
    retic_w = warp_periodic(retic, wx, wy, 4.2, 4.2)

    # Toner cluster density envelope
    cluster = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 / ((fx * fx + fy * fy + 2.0) ** 0.9))
            * math.exp(-((fx * fx + fy * fy) / (34.0 ** 2)))
        ),
    )
    # Crisp high-frequency Xerox micro-grit
    grit = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (55.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (235.0 ** 2)))
        ),
    )

    # Sharp crisp Xerox toner specks (bright sparks + dark ink pores, finer micro-grit)
    specks = [0.0] * (TILE_SIZE * TILE_SIZE)
    add_periodic_flecks(
        specks,
        rng,
        count=1100,
        radius_range=(0.42, 1.25),
        amp_range=(0.7, 5.8),
        power=2.3,
        signed_prob=0.22,
    )

    raw = [0.0] * (TILE_SIZE * TILE_SIZE)
    for i in range(TILE_SIZE * TILE_SIZE):
        # Nonlinear reticulation ridges + clustered heavy-tailed toner spikes -> high kurtosis
        r_pos = max(0.0, retic_w[i] - 0.50) ** 1.65
        r_neg = max(0.0, -retic_w[i] - 0.65) ** 1.35
        env = max(0.22, 0.78 + 0.48 * cluster[i])
        g = grit[i]
        g_sharp = math.copysign(abs(g) ** 1.50, g) * env
        raw[i] = 1.60 * r_pos - 0.75 * r_neg + 0.85 * g_sharp + 1.05 * specks[i]

    return calibrate_to_u8(raw, target_mean=44.0, target_std=38.0)


def gen_grit_scratched_print(rng: DeterministicRng) -> bytes:
    """12. Distressed horizontal scratched print grit (mean ~82, std ~55, high contrast)."""
    wx, wy = spectral_pair(
        rng,
        lambda fx, fy: (1.0 / ((fx * fx + fy * fy + 2.5) ** 1.15)) if (fx * fx + fy * fy) <= 196 else 0.0,
    )
    # High-contrast distressed print wear blotches
    wear = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 / (((fx * 0.72) ** 2 + (fy * 1.35) ** 2 + 1.8) ** 0.95))
            * math.exp(-((fx * fx + fy * fy) / (38.0 ** 2)))
        ),
    )
    wear = warp_periodic(wear, wx, wy, 10.0, 4.0)

    # Strong horizontal abrasion / roller drag distress
    horiz_drag = spectral_single(
        rng,
        lambda fx, fy: (
            math.exp(-((fx / 8.0) ** 2))
            * (1.0 - math.exp(-((fy / 5.0) ** 2)))
            * math.exp(-((fy / 175.0) ** 2))
            / ((fy * fy + 10.0) ** 0.25)
        ),
    )

    # Coarse print grit
    grit = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (45.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (225.0 ** 2)))
        ),
    )

    # Wrapped horizontal scratches (straight crisp hair scratches + ragged horizontal scuffs)
    scratches = [0.0] * (TILE_SIZE * TILE_SIZE)
    # Fine crisp bright & dark horizontal hair scratches (nearly straight, like film/print transport)
    add_periodic_fibers(
        scratches,
        rng,
        count=230,
        len_range=(65.0, 340.0),
        angle_center=0.0,
        angle_spread=0.014,
        width_range=(0.45, 1.15),
        amp_range=(1.4, 4.4),
        curve_amp=0.00022,
        signed=True,
    )
    # Broader distressed horizontal abrasion streaks
    add_periodic_fibers(
        scratches,
        rng,
        count=55,
        len_range=(90.0, 310.0),
        angle_center=0.0,
        angle_spread=0.022,
        width_range=(1.4, 3.0),
        amp_range=(0.8, 2.4),
        curve_amp=0.00025,
        signed=True,
    )
    # Small worn dust specks & emulsion pinholes
    add_periodic_flecks(
        scratches,
        rng,
        count=420,
        radius_range=(0.5, 1.5),
        amp_range=(1.0, 3.6),
        power=2.0,
        signed_prob=0.45,
    )
    scratches = normalize_field(scratches)

    raw = [0.0] * (TILE_SIZE * TILE_SIZE)
    for i in range(TILE_SIZE * TILE_SIZE):
        base = math.tanh(1.35 * (0.46 * wear[i] + 0.58 * horiz_drag[i]))
        raw[i] = 0.62 * base + 0.62 * scratches[i] + 0.28 * grit[i]

    return calibrate_to_u8(raw, target_mean=82.0, target_std=55.0)


def gen_base_organic_grain(rng: DeterministicRng) -> bytes:
    """13. Neutral-50% gray soft-light organic film grain (mean ~128, std ~17, zero shift)."""
    # Symmetric isotropic soft organic film clumps (~2-3.5px)
    clumps = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (28.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (145.0 ** 2)))
        ),
    )
    # Fine velvety high-freq tail
    fine = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (110.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (215.0 ** 2)))
        ),
    )
    # Gentle organic breathing
    mid = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (8.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (36.0 ** 2)))
        ),
    )
    raw = [0.76 * clumps[i] + 0.30 * fine[i] + 0.14 * mid[i] for i in range(TILE_SIZE * TILE_SIZE)]
    return calibrate_to_u8(raw, target_mean=128.0, target_std=17.0)


def gen_base_halftone_screen(rng: DeterministicRng) -> bytes:
    """14. Neutral-50% gray soft-light periodic 45-deg offset halftone screen (mean ~124, std ~22)."""
    n = TILE_SIZE
    # M=64 divides 512 cleanly -> exact periodic 45-degree rotated offset dot lattice
    # (8px axis period, 5.66px diagonal dot-to-dot spacing, zero seam discontinuity).
    # Symmetric sub-cell shift (1.5 px) aligns wrap borders to mean screen slope.
    m = 64
    scale_ang = 2.0 * math.pi * m / n
    shift = 1.5

    # Subtle high-mid organic offset ink/paper micro-variation (even across tile, no macro clouds)
    ink_var = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (24.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (120.0 ** 2)))
        ),
    )
    paper_micro = spectral_single(
        rng,
        lambda fx, fy: (
            (1.0 - math.exp(-((fx * fx + fy * fy) / (55.0 ** 2))))
            * math.exp(-((fx * fx + fy * fy) / (185.0 ** 2)))
        ),
    )

    cos = math.cos
    tanh = math.tanh
    raw = [0.0] * (n * n)
    for y in range(n):
        row_off = y * n
        sy = y + shift
        for x in range(n):
            i = row_off + x
            sx = x + shift
            u = scale_ang * (sx + sy)
            v = scale_ang * (sx - sy)
            # Analytic 45-degree circular dot screen with soft offset dot-gain profile
            dot = 0.5 * (cos(u) + cos(v))
            shaped_dot = tanh(1.45 * (dot + 0.035 * ink_var[i]))
            raw[i] = shaped_dot + 0.06 * paper_micro[i] + 0.025 * ink_var[i]

    return calibrate_to_u8(raw, target_mean=124.0, target_std=22.0)


# ---------------------------------------------------------------------------
# Texture Specification Table (exact 14-file contract)
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class TextureSpec:
    id: str
    filename: str
    category: str
    target_mean: float
    target_std: float
    description: str
    generator: Callable[[DeterministicRng], bytes]


TEXTURE_SPECS: tuple[TextureSpec, ...] = (
    TextureSpec(
        id="paper_cotton_rag",
        filename="paper_cotton_rag.png",
        category="paper",
        target_mean=180.0,
        target_std=26.0,
        description="Bright textured cotton rag paper with subtle horizontal fiber anisotropy and organic paper tooth",
        generator=gen_paper_cotton_rag,
    ),
    TextureSpec(
        id="paper_baryta_tooth",
        filename="paper_baryta_tooth.png",
        category="paper",
        target_mean=102.0,
        target_std=14.0,
        description="Midtone silver-gelatin baryta paper with gentle horizontal fiber and fine eggshell tooth",
        generator=gen_paper_baryta_tooth,
    ),
    TextureSpec(
        id="paper_mottled_pulp",
        filename="paper_mottled_pulp.png",
        category="paper",
        target_mean=100.0,
        target_std=17.0,
        description="Coarse handmade mottled pulp and darkroom wash clouds with rich multi-scale low+mid frequency clouds",
        generator=gen_paper_mottled_pulp,
    ),
    TextureSpec(
        id="paper_laid_vertical",
        filename="paper_laid_vertical.png",
        category="paper",
        target_mean=34.0,
        target_std=6.0,
        description="Subtle vertically laid and roller-textured archival paper with strong vertical fiber anisotropy",
        generator=gen_paper_laid_vertical,
    ),
    TextureSpec(
        id="fiber_brushed_horizontal",
        filename="fiber_brushed_horizontal.png",
        category="fiber",
        target_mean=38.0,
        target_std=8.0,
        description="Brushed horizontal organic paper and scanner fibers with strong horizontal streak autocorrelation",
        generator=gen_fiber_brushed_horizontal,
    ),
    TextureSpec(
        id="fiber_ribbed_micro",
        filename="fiber_ribbed_micro.png",
        category="fiber",
        target_mean=20.0,
        target_std=10.0,
        description="Fine high-frequency vertical micro-ribbing with sparse bright paper and dust flecks",
        generator=gen_fiber_ribbed_micro,
    ),
    TextureSpec(
        id="grain_fine_35mm",
        filename="grain_fine_35mm.png",
        category="grain",
        target_mean=20.0,
        target_std=6.0,
        description="Clean classic fine isotropic 35mm dark-base film grain with smooth clumps and no harsh spikes",
        generator=gen_grain_fine_35mm,
    ),
    TextureSpec(
        id="grain_high_iso",
        filename="grain_high_iso.png",
        category="grain",
        target_mean=42.0,
        target_std=24.0,
        description="Crisp high-ISO color negative grain with fine sharp Gaussian-like dye clumps",
        generator=gen_grain_high_iso,
    ),
    TextureSpec(
        id="grain_velvet_matte",
        filename="grain_velvet_matte.png",
        category="grain",
        target_mean=23.0,
        target_std=4.0,
        description="Ultra-subtle dark matte film haze with very fine low-amplitude velvety noise",
        generator=gen_grain_velvet_matte,
    ),
    TextureSpec(
        id="grain_heavy_emulsion",
        filename="grain_heavy_emulsion.png",
        category="grain",
        target_mean=60.0,
        target_std=22.0,
        description="Gritty coarse analog emulsion grain with subtle dual-scale macro patina blotches",
        generator=gen_grain_heavy_emulsion,
    ),
    TextureSpec(
        id="grit_xerox_reticulation",
        filename="grit_xerox_reticulation.png",
        category="grit",
        target_mean=44.0,
        target_std=38.0,
        description="Heavy darkroom reticulation and Xerox toner grit with high kurtosis crisp dark/bright micro-grit",
        generator=gen_grit_xerox_reticulation,
    ),
    TextureSpec(
        id="grit_scratched_print",
        filename="grit_scratched_print.png",
        category="grit",
        target_mean=82.0,
        target_std=55.0,
        description="Distressed horizontal scratched print grit with strong horizontal scratches and high contrast",
        generator=gen_grit_scratched_print,
    ),
    TextureSpec(
        id="base_organic_grain",
        filename="base_organic_grain.png",
        category="base",
        target_mean=128.0,
        target_std=17.0,
        description="Neutral-50% gray soft-light organic film grain with isotropic soft clumps and zero exposure shift",
        generator=gen_base_organic_grain,
    ),
    TextureSpec(
        id="base_halftone_screen",
        filename="base_halftone_screen.png",
        category="base",
        target_mean=124.0,
        target_std=22.0,
        description="Neutral-50% gray soft-light periodic rotated 45-degree offset halftone dot screen",
        generator=gen_base_halftone_screen,
    ),
)


# ---------------------------------------------------------------------------
# Pure-stdlib 8-bit Grayscale PNG Encoder & Decoder (adaptive row filters)
# ---------------------------------------------------------------------------

def _png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(data, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def encode_gray8_png(pixels: bytes, width: int, height: int) -> bytes:
    """Encode 8-bit grayscale (`L` / `R8Unorm`) PNG with adaptive None/Sub/Up/Avg/Paeth filtering."""
    assert len(pixels) == width * height
    filtered = bytearray()
    prev = bytes(width)

    for y in range(height):
        row = pixels[y * width : (y + 1) * width]

        # Candidate 0: None
        best_type = 0
        best_row = row
        best_score = sum(b if b < 128 else 256 - b for b in row)

        # Candidate 1: Sub
        sub_row = bytearray(width)
        s_score = 0
        a = 0
        for x in range(width):
            v = (row[x] - a) & 0xFF
            sub_row[x] = v
            s_score += v if v < 128 else 256 - v
            a = row[x]
        if s_score < best_score:
            best_score = s_score
            best_type = 1
            best_row = sub_row

        # Candidate 2: Up
        up_row = bytearray(width)
        u_score = 0
        for x in range(width):
            v = (row[x] - prev[x]) & 0xFF
            up_row[x] = v
            u_score += v if v < 128 else 256 - v
        if u_score < best_score:
            best_score = u_score
            best_type = 2
            best_row = up_row

        # Candidate 3: Average
        avg_row = bytearray(width)
        avg_score = 0
        a = 0
        for x in range(width):
            v = (row[x] - ((a + prev[x]) >> 1)) & 0xFF
            avg_row[x] = v
            avg_score += v if v < 128 else 256 - v
            a = row[x]
        if avg_score < best_score:
            best_score = avg_score
            best_type = 3
            best_row = avg_row

        # Candidate 4: Paeth
        paeth_row = bytearray(width)
        p_score = 0
        a = 0
        c = 0
        for x in range(width):
            b = prev[x]
            v = (row[x] - _paeth(a, b, c)) & 0xFF
            paeth_row[x] = v
            p_score += v if v < 128 else 256 - v
            a = row[x]
            c = b
        if p_score < best_score:
            best_type = 4
            best_row = paeth_row

        filtered.append(best_type)
        filtered.extend(best_row)
        prev = row

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)
    compressed = zlib.compress(bytes(filtered), level=9)
    text_sw = b"Software\x00Rune Darkroom scripts/generate_textures.py"
    text_lic = b"License\x00MIT"

    return b"".join(
        [
            b"\x89PNG\r\n\x1a\n",
            _png_chunk(b"IHDR", ihdr),
            _png_chunk(b"tEXt", text_sw),
            _png_chunk(b"tEXt", text_lic),
            _png_chunk(b"IDAT", compressed),
            _png_chunk(b"IEND", b""),
        ]
    )


def decode_gray8_png(png_bytes: bytes) -> tuple[int, int, int, int, bytes]:
    """Decode and strictly verify an 8-bit grayscale PNG. Returns (w, h, bit_depth, color_type, pixels)."""
    if png_bytes[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("Invalid PNG signature")
    pos = 8
    width = height = bit_depth = color_type = 0
    idat_parts: list[bytes] = []
    while pos < len(png_bytes):
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        ctype = png_bytes[pos + 4 : pos + 8]
        cdata = png_bytes[pos + 8 : pos + 8 + length]
        crc_stored = struct.unpack(">I", png_bytes[pos + 8 + length : pos + 12 + length])[0]
        crc_calc = zlib.crc32(cdata, zlib.crc32(ctype)) & 0xFFFFFFFF
        if crc_stored != crc_calc:
            raise ValueError(f"CRC mismatch in chunk {ctype!r}")
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(">IIBBBBB", cdata)
            if comp != 0 or filt != 0 or interlace != 0:
                raise ValueError(f"Unsupported PNG flags: comp={comp} filt={filt} interlace={interlace}")
        elif ctype == b"IDAT":
            idat_parts.append(cdata)
        elif ctype == b"IEND":
            break

    if bit_depth != 8 or color_type != 0:
        raise ValueError(f"Expected 8-bit grayscale PNG, got bit_depth={bit_depth}, color_type={color_type}")

    raw = zlib.decompress(b"".join(idat_parts))
    stride = width + 1
    if len(raw) != height * stride:
        raise ValueError(f"Unexpected decompressed size: {len(raw)} != {height * stride}")

    pixels = bytearray(width * height)
    prev = bytearray(width)
    for y in range(height):
        ftype = raw[y * stride]
        src = raw[y * stride + 1 : (y + 1) * stride]
        cur = bytearray(width)
        if ftype == 0:
            cur[:] = src
        elif ftype == 1:
            a = 0
            for x in range(width):
                a = (src[x] + a) & 0xFF
                cur[x] = a
        elif ftype == 2:
            for x in range(width):
                cur[x] = (src[x] + prev[x]) & 0xFF
        elif ftype == 3:
            a = 0
            for x in range(width):
                a = (src[x] + ((a + prev[x]) >> 1)) & 0xFF
                cur[x] = a
        elif ftype == 4:
            a = 0
            c = 0
            for x in range(width):
                b = prev[x]
                a = (src[x] + _paeth(a, b, c)) & 0xFF
                cur[x] = a
                c = b
        else:
            raise ValueError(f"Unknown PNG filter type: {ftype}")
        pixels[y * width : (y + 1) * width] = cur
        prev = cur

    return width, height, bit_depth, color_type, bytes(pixels)


# ---------------------------------------------------------------------------
# Statistical & Seamlessness Verification
# ---------------------------------------------------------------------------

def analyze_tile(pixels: bytes, width: int, height: int) -> dict[str, float | int]:
    n = width * height
    s1 = sum(pixels)
    mean = s1 / n
    m2 = 0.0
    m4 = 0.0
    pmin = 255
    pmax = 0
    for p in pixels:
        if p < pmin:
            pmin = p
        if p > pmax:
            pmax = p
        d = p - mean
        d2 = d * d
        m2 += d2
        m4 += d2 * d2
    var = m2 / n
    std = math.sqrt(var)
    kurtosis = (m4 / n) / (var * var) if var > 1e-12 else 0.0

    # Per-column and per-row gradient distributions (comparing wrap edge 511->0 against all interior edges)
    col_diffs = [0.0] * width
    for x in range(width):
        nx = (x + 1) % width
        acc = 0
        for y in range(height):
            row = y * width
            acc += abs(pixels[row + nx] - pixels[row + x])
        col_diffs[x] = acc / height

    row_diffs = [0.0] * height
    for y in range(height):
        ny = (y + 1) % height
        r0 = y * width
        r1 = ny * width
        acc = 0
        for x in range(width):
            acc += abs(pixels[r1 + x] - pixels[r0 + x])
        row_diffs[y] = acc / width

    mean_int_dx = sum(col_diffs[:-1]) / (width - 1)
    std_int_dx = math.sqrt(sum((v - mean_int_dx) ** 2 for v in col_diffs[:-1]) / (width - 1))
    mean_seam_dx = col_diffs[-1]

    mean_int_dy = sum(row_diffs[:-1]) / (height - 1)
    std_int_dy = math.sqrt(sum((v - mean_int_dy) ** 2 for v in row_diffs[:-1]) / (height - 1))
    mean_seam_dy = row_diffs[-1]

    seam_ratio_x = mean_seam_dx / mean_int_dx if mean_int_dx > 1e-9 else 1.0
    seam_ratio_y = mean_seam_dy / mean_int_dy if mean_int_dy > 1e-9 else 1.0
    seam_z_x = (mean_seam_dx - mean_int_dx) / std_int_dx if std_int_dx > 1e-9 else 0.0
    seam_z_y = (mean_seam_dy - mean_int_dy) / std_int_dy if std_int_dy > 1e-9 else 0.0
    # grad_xy_ratio > 1 means steeper changes along X (vertical lines/ribs);
    # grad_xy_ratio < 1 means steeper changes along Y (horizontal fibers/scratches).
    grad_xy_ratio = mean_int_dx / mean_int_dy if mean_int_dy > 1e-9 else 1.0

    return {
        "mean": round(mean, 3),
        "std": round(std, 3),
        "min": pmin,
        "max": pmax,
        "kurtosis": round(kurtosis, 3),
        "seam_ratio_x": round(seam_ratio_x, 4),
        "seam_ratio_y": round(seam_ratio_y, 4),
        "seam_z_x": round(seam_z_x, 3),
        "seam_z_y": round(seam_z_y, 3),
        "grad_xy_ratio": round(grad_xy_ratio, 4),
    }


def _generate_one(args: tuple[int, str]) -> dict[str, object]:
    index, out_dir_str = args
    spec = TEXTURE_SPECS[index]
    t0 = time.perf_counter()
    rng = DeterministicRng(seed_for_texture(spec.id))
    pixels = spec.generator(rng)
    png_bytes = encode_gray8_png(pixels, TILE_SIZE, TILE_SIZE)
    out_path = Path(out_dir_str) / spec.filename
    out_path.write_bytes(png_bytes)

    # Round-trip verify decoded PNG bytes
    w, h, bd, ct, decoded = decode_gray8_png(png_bytes)
    assert (w, h, bd, ct) == (TILE_SIZE, TILE_SIZE, 8, 0)
    assert decoded == pixels

    stats = analyze_tile(decoded, w, h)
    elapsed = time.perf_counter() - t0
    return {
        "id": spec.id,
        "filename": spec.filename,
        "category": spec.category,
        "description": spec.description,
        "width": w,
        "height": h,
        "target_mean": spec.target_mean,
        "target_std": spec.target_std,
        "mean": stats["mean"],
        "std": stats["std"],
        "min": stats["min"],
        "max": stats["max"],
        "kurtosis": stats["kurtosis"],
        "seam_ratio_x": stats["seam_ratio_x"],
        "seam_ratio_y": stats["seam_ratio_y"],
        "grad_xy_ratio": stats["grad_xy_ratio"],
        "bytes": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
        "license": "MIT",
        "elapsed_s": round(elapsed, 2),
    }


def verify_directory(out_dir: Path) -> list[dict[str, object]]:
    results: list[dict[str, object]] = []
    total_bytes = 0
    errors: list[str] = []

    for spec in TEXTURE_SPECS:
        p = out_dir / spec.filename
        if not p.is_file():
            errors.append(f"Missing texture file: {p}")
            continue
        raw = p.read_bytes()
        total_bytes += len(raw)
        w, h, bd, ct, pixels = decode_gray8_png(raw)
        if (w, h, bd, ct) != (TILE_SIZE, TILE_SIZE, 8, 0):
            errors.append(f"{spec.filename}: invalid format {(w, h, bd, ct)}")
        stats = analyze_tile(pixels, w, h)
        mean_err = abs(float(stats["mean"]) - spec.target_mean)
        std_err = abs(float(stats["std"]) - spec.target_std)
        szx = abs(float(stats["seam_z_x"]))
        szy = abs(float(stats["seam_z_y"]))

        if mean_err > 1.0:
            errors.append(f"{spec.filename}: mean {stats['mean']} too far from target {spec.target_mean}")
        if std_err > 1.0:
            errors.append(f"{spec.filename}: std {stats['std']} too far from target {spec.target_std}")
        if szx > 3.0:
            errors.append(f"{spec.filename}: X wrap seam z-score {stats['seam_z_x']} exceeds 3.0 sigma")
        if szy > 3.0:
            errors.append(f"{spec.filename}: Y wrap seam z-score {stats['seam_z_y']} exceeds 3.0 sigma")

        results.append(
            {
                "id": spec.id,
                "filename": spec.filename,
                "category": spec.category,
                "description": spec.description,
                "width": w,
                "height": h,
                "mean": stats["mean"],
                "std": stats["std"],
                "min": stats["min"],
                "max": stats["max"],
                "kurtosis": stats["kurtosis"],
                "seam_ratio_x": stats["seam_ratio_x"],
                "seam_ratio_y": stats["seam_ratio_y"],
                "seam_z_x": stats["seam_z_x"],
                "seam_z_y": stats["seam_z_y"],
                "grad_xy_ratio": stats["grad_xy_ratio"],
                "bytes": len(raw),
                "sha256": hashlib.sha256(raw).hexdigest(),
                "license": "MIT",
            }
        )

    if total_bytes > MAX_TOTAL_BYTES:
        errors.append(f"Total size {total_bytes} bytes exceeds budget {MAX_TOTAL_BYTES} bytes (3.5 MiB)")

    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        raise SystemExit(1)

    return results


def print_summary_table(entries: list[dict[str, object]]) -> None:
    total_bytes = sum(int(e["bytes"]) for e in entries)
    header = (
        f"{'ID':<26} {'Cat':<6} {'Mean':>7} {'Std':>6} {'Min':>4} {'Max':>4} "
        f"{'Kurt':>6} {'SeamX':>6} {'SeamY':>6} {'Gxy':>6} {'KB':>7}"
    )
    print(header)
    print("-" * len(header))
    for e in entries:
        print(
            f"{e['id']:<26} {e['category']:<6} "
            f"{float(e['mean']):>7.2f} {float(e['std']):>6.2f} "
            f"{int(e['min']):>4d} {int(e['max']):>4d} "
            f"{float(e['kurtosis']):>6.2f} "
            f"{float(e['seam_ratio_x']):>6.3f} {float(e['seam_ratio_y']):>6.3f} "
            f"{float(e['grad_xy_ratio']):>6.3f} "
            f"{int(e['bytes']) / 1024.0:>7.1f}"
        )
    print("-" * len(header))
    print(
        f"Total: {len(entries)} tiles | {total_bytes:,} bytes "
        f"({total_bytes / (1024 * 1024):.2f} MiB / 3.50 MiB budget)"
    )


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate 14 seamless 512x512 R8 analog textures.")
    repo_root = Path(__file__).resolve().parent.parent
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=repo_root / "assets" / "textures",
        help="Output directory for PNG textures and manifest.json",
    )
    parser.add_argument(
        "--workers",
        type=int,
        default=min(os.cpu_count() or 4, 8),
        help="Number of parallel worker processes",
    )
    parser.add_argument(
        "--verify-only",
        action="store_true",
        help="Only verify existing textures in --out-dir without regenerating",
    )
    args = parser.parse_args()
    out_dir: Path = args.out_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    if args.verify_only:
        entries = verify_directory(out_dir)
        print_summary_table(entries)
        print("Verification PASSED.")
        return

    t0 = time.perf_counter()
    tasks = [(i, str(out_dir)) for i in range(len(TEXTURE_SPECS))]
    if args.workers > 1:
        with mp.Pool(processes=args.workers) as pool:
            entries = pool.map(_generate_one, tasks)
    else:
        entries = [_generate_one(t) for t in tasks]

    # Run independent full verification pass over written files on disk
    verified = verify_directory(out_dir)
    total_bytes = sum(int(e["bytes"]) for e in verified)

    manifest = {
        "schema_version": 1,
        "license": "MIT",
        "tile_size": TILE_SIZE,
        "format": "R8Unorm",
        "generator": "scripts/generate_textures.py",
        "total_bytes": total_bytes,
        "textures": verified,
    }
    manifest_path = out_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    elapsed = time.perf_counter() - t0
    print_summary_table(verified)
    print(f"Wrote {manifest_path} in {elapsed:.2f}s. Verification PASSED.")


if __name__ == "__main__":
    main()
