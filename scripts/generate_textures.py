#!/usr/bin/env python3
"""Deterministic, zero-dependency generator for Darkrune's 14 seamless 1024x1024 R8 textures.

Every tile is original, MIT-licensed and exactly periodic on the 1024x1024 torus. Materials are
built from what they are physically made of rather than from generic noise:

* film grain is a Boolean model (Newson et al. 2017): Poisson-scattered silver grains with
  log-normal radii, whose clustering follows a density field;
* paper is a height field (felt marks, flocs, individually drawn fibres) lit from the side;
* laid paper has ~1 mm laid lines crossed by ~25 mm chain lines;
* reticulation is a wrinkle network that toner and silver collect on;
* the halftone is an amplitude-modulated 45 degree dot screen with ink gain and dot jitter.

A tile normally covers 0.25..0.5 of the photo's short edge, so one texel is about one pixel of a
4000 px short edge. Anything below `LOW_FREQ_CUTOFF` cycles per tile is removed, because a large
soft blob is what gives a repeating tile away.

Usage:
    python3 scripts/generate_textures.py
    python3 scripts/generate_textures.py --verify-only
    python3 scripts/generate_textures.py --workers 4 --only paper_cotton_rag,grain_high_iso
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import multiprocessing as mp
import os
import random
import struct
import sys
import time
import zlib
from cmath import rect
from dataclasses import dataclass
from itertools import accumulate
from operator import add, itemgetter, mul, sub
from pathlib import Path
from typing import Callable, Iterable

TILE_SIZE = 1024
N = TILE_SIZE
TAU = 2.0 * math.pi

MAX_TOTAL_BYTES = 12 * 1024 * 1024
LOW_FREQ_CUTOFF = 4.0  # cycles per tile; everything below this radius counts as "low frequency"
MAX_LOW_FREQ_SHARE = 0.01  # share of the tile's variance allowed below the cutoff
MAX_SEAM_Z = 3.0  # wrap-edge gradient vs. the distribution of interior gradients
MAX_CLIPPED_SHARE = 0.005  # share of texels at exactly 0 or 255
MIN_STD = 8.0  # anything flatter is invisible once blended

Field = list[float]


# ---------------------------------------------------------------------------
# Deterministic randomness
# ---------------------------------------------------------------------------

class Rng:
    """Mersenne Twister `random()`, whose sequence Python guarantees across versions, plus the
    derived draws we need (the stdlib's own `gauss` etc. carry no such guarantee)."""

    def __init__(self, texture_id: str) -> None:
        digest = hashlib.sha256(f"darkrune:texture:v2:{texture_id}".encode()).digest()
        self.uniform = random.Random(int.from_bytes(digest[:8], "little")).random

    def range(self, lo: float, hi: float) -> float:
        return lo + (hi - lo) * self.uniform()

    def gauss(self) -> float:
        return math.sqrt(-2.0 * math.log(1.0 - self.uniform())) * math.cos(TAU * self.uniform())


# ---------------------------------------------------------------------------
# Field helpers (a field is a flat, row-major list of N*N floats on the torus)
# ---------------------------------------------------------------------------

def normalize(field: Field) -> Field:
    """Zero mean, unit standard deviation."""
    mean = math.fsum(field) / len(field)
    var = math.fsum((v - mean) ** 2 for v in field) / len(field)
    k = 1.0 / math.sqrt(var) if var > 1e-18 else 0.0
    return [(v - mean) * k for v in field]


def mix(*terms: tuple[float, Field]) -> Field:
    """Weighted sum of fields."""
    weights = [w for w, _ in terms]
    return [sum(map(mul, weights, vals)) for vals in zip(*(f for _, f in terms))]


def roll(field: Field, dx: int, dy: int) -> Field:
    """Returns g with g(x, y) = field(x + dx, y + dy), wrapping at the edges."""
    dy = (dy % N) * N
    out = field[dy:] + field[:dy]
    dx %= N
    if dx:
        out = [v for r in range(0, N * N, N) for v in out[r + dx : r + N] + out[r : r + dx]]
    return out


def blur(field: Field, sigma: float) -> Field:
    """Small separable Gaussian blur."""
    rad = max(1, math.ceil(sigma * 2.5))
    taps = [math.exp(-0.5 * (i / sigma) ** 2) for i in range(-rad, rad + 1)]
    norm = 1.0 / sum(taps)
    taps = [t * norm for t in taps]
    for horizontal in (True, False):
        shifted = [
            roll(field, i, 0) if horizontal else roll(field, 0, i) for i in range(-rad, rad + 1)
        ]
        field = mix(*zip(taps, shifted))
    return field


def warp(field: Field, dx: Field, dy: Field, amount: float) -> Field:
    """Bilinear domain warp by `amount` texels per unit of dx/dy."""
    mask = N - 1
    out = [0.0] * (N * N)
    for i in range(N * N):
        sx = (i & mask) + amount * dx[i] + N
        sy = (i // N) + amount * dy[i] + N
        x0 = int(sx)
        y0 = int(sy)
        fx = sx - x0
        fy = sy - y0
        r0 = (y0 & mask) * N
        r1 = ((y0 + 1) & mask) * N
        x1 = (x0 + 1) & mask
        x0 &= mask
        top = field[r0 + x0] * (1.0 - fx) + field[r0 + x1] * fx
        bot = field[r1 + x0] * (1.0 - fx) + field[r1 + x1] * fx
        out[i] = top * (1.0 - fy) + bot * fy
    return out


def relief(height: Field, strength: float = 1.0) -> Field:
    """Lights a height field from the upper left, the way raking light shows up paper tooth."""
    lit = [b - a for a, b in zip(roll(height, -1, -1), roll(height, 1, 1))]
    return [strength * v for v in lit]


def remove_low_frequencies(field: Field, cutoff: float = LOW_FREQ_CUTOFF) -> Field:
    """Subtracts every Fourier mode whose radius is below `cutoff` cycles per tile."""
    k_max = math.ceil(cutoff) - 1
    basis = [[1.0] * N]
    freq = [0]
    for k in range(1, k_max + 1):
        basis.append([math.cos(TAU * k * i / N) for i in range(N)])
        basis.append([math.sin(TAU * k * i / N) for i in range(N)])
        freq += [k, k]
    rows = [field[r : r + N] for r in range(0, N * N, N)]
    by_kx = [[sum(map(mul, row, b)) for row in rows] for b in basis]
    # low(y) for each horizontal mode, keeping only vertical modes inside the radius
    low_cols = []
    for kx, col in zip(freq, by_kx):
        acc = [0.0] * N
        for ky, b in zip(freq, basis):
            if kx * kx + ky * ky < cutoff * cutoff:
                norm = (2.0 if kx else 1.0) * (2.0 if ky else 1.0) / (N * N)
                c = norm * sum(map(mul, col, b))
                acc = [a + c * v for a, v in zip(acc, b)]
        low_cols.append(acc)
    out: Field = []
    columns = list(zip(*basis))
    for row, coeffs in zip(rows, zip(*low_cols)):
        out += [v - sum(map(mul, coeffs, c)) for v, c in zip(row, columns)]
    return out


# ---------------------------------------------------------------------------
# Spectral synthesis: exactly periodic Gaussian fields with a chosen spectrum
# ---------------------------------------------------------------------------

_BITS = N.bit_length() - 1
_UNSHUFFLE = itemgetter(*(int(format(i, f"0{_BITS}b")[::-1], 2) for i in range(N)))
_TWIDDLES = [[rect(1.0, TAU * ((i >> s) << s) / N) for i in range(N // 2)] for s in range(_BITS)]


def _ifft(x: list[complex]) -> tuple[complex, ...]:
    """Unnormalized inverse FFT (constant-geometry radix-2, so each stage is three `map`s)."""
    half = N // 2
    for tw in _TWIDDLES:
        a, b = x[:half], x[half:]
        y = [0j] * N
        y[0::2] = map(add, a, b)
        y[1::2] = map(mul, map(sub, a, b), tw)
        x = y
    return _UNSHUFFLE(x)


def spectral_pair(rng: Rng, amplitude: Callable[[float, float], float]) -> tuple[Field, Field]:
    """Two independent unit-variance fields with amplitude spectrum `amplitude(|fx|, |fy|)`
    (in cycles per tile). Modes below `LOW_FREQ_CUTOFF` are always zero."""
    uniform = rng.uniform
    log, sqrt = math.log, math.sqrt
    half = N // 2
    lowest = LOW_FREQ_CUTOFF**2
    quadrant = [
        [amplitude(fx, fy) if fx * fx + fy * fy >= lowest else 0.0 for fx in range(half + 1)]
        for fy in range(half + 1)
    ]
    rows = []
    for ky in range(N):
        q = quadrant[min(ky, N - ky)]
        if max(q) < 1e-9:
            rows.append((0j,) * N)
            continue
        weights = q + q[half - 1 : 0 : -1]
        rows.append(
            _ifft([rect(w * sqrt(-log(1.0 - uniform())), TAU * uniform()) for w in weights])
        )
    columns = [_ifft(list(col)) for col in zip(*rows)]
    flat = [v for row in zip(*columns) for v in row]
    return normalize([v.real for v in flat]), normalize([v.imag for v in flat])


def band(center: float, octaves: float, stretch_x: float = 1.0) -> Callable[[float, float], float]:
    """Log-Gaussian ring around `center` cycles per tile. `stretch_x` > 1 elongates features
    horizontally, < 1 vertically."""
    k = 1.0 / (octaves * octaves)

    def amplitude(fx: float, fy: float) -> float:
        f = math.hypot(fx * stretch_x, fy)
        # Divide by sqrt(f): constant power per ring instead of per mode.
        return math.exp(-k * math.log2(f / center) ** 2) / math.sqrt(f) if f > 0.0 else 0.0

    return amplitude


# ---------------------------------------------------------------------------
# Stamping: silver grains, fibres, scratches, specks
# ---------------------------------------------------------------------------

_PAD = 24
_STRIDE = N + 2 * _PAD
_SUB = 4  # sub-texel positions per axis


class Canvas:
    """Additive accumulation buffer with a border that is folded back to wrap around."""

    def __init__(self) -> None:
        self.buf = [0.0] * (_STRIDE * _STRIDE)

    def stamp(self, x: float, y: float, brush: "Brush", amp: float = 1.0) -> None:
        qx = int((x % N) * _SUB)
        qy = int((y % N) * _SUB)
        base = (qy // _SUB + _PAD) * _STRIDE + qx // _SUB + _PAD
        buf = self.buf
        for offset, w in brush.kernels[(qy % _SUB) * _SUB + qx % _SUB]:
            buf[base + offset] += w * amp

    def field(self) -> Field:
        buf = self.buf
        rows = [buf[r * _STRIDE : (r + 1) * _STRIDE] for r in range(_STRIDE)]
        for i in range(_PAD):
            rows[N + i] = list(map(add, rows[N + i], rows[i]))
            rows[_PAD + i] = list(map(add, rows[_PAD + i], rows[N + _PAD + i]))
        out: Field = []
        for row in rows[_PAD : N + _PAD]:
            body = row[_PAD : N + _PAD]
            body[:_PAD] = map(add, body[:_PAD], row[N + _PAD :])
            body[-_PAD:] = map(add, body[-_PAD:], row[:_PAD])
            out += body
        return out


class Brush:
    """Anti-aliased elliptical dot, pre-rasterized at `_SUB`^2 sub-texel offsets.

    `edge` is the width of the falloff in texels: ~1 is a crisp disk, larger is a soft cloud."""

    def __init__(self, radius: float, edge: float = 1.0, aspect: float = 1.0, angle: float = 0.0):
        reach = math.ceil(radius * max(aspect, 1.0) + edge) + 1
        assert reach <= _PAD, "brush larger than the wrap border"
        ca, sa = math.cos(angle), math.sin(angle)
        self.kernels = []
        for sub_y in range(_SUB):
            for sub_x in range(_SUB):
                cx, cy = (sub_x + 0.5) / _SUB, (sub_y + 0.5) / _SUB
                kernel = []
                for oy in range(-reach, reach + 1):
                    for ox in range(-reach, reach + 1):
                        dx, dy = ox + 0.5 - cx, oy + 0.5 - cy
                        u = (dx * ca + dy * sa) / aspect
                        v = -dx * sa + dy * ca
                        t = (radius + 0.5 * edge - math.hypot(u, v)) / edge
                        if t > 0.02:
                            w = 1.0 if t >= 1.0 else t * t * (3.0 - 2.0 * t)
                            kernel.append((oy * _STRIDE + ox, w))
                self.kernels.append(kernel)


def scatter_grains(
    rng: Rng,
    coverage: float,
    radius: float,
    sigma: float,
    edge: float = 1.0,
    density: Field | None = None,
) -> Field:
    """Boolean-model film grain: optical depth of Poisson-scattered grains.

    `radius` is the median of a log-normal distribution with log-std `sigma`; `coverage` is the
    mean number of grains over a texel; `density` (0..1) thins them out locally."""
    sizes = 12
    brushes = []
    mean_area = 0.0
    for i in range(sizes):
        # Stratified normal quantiles via bisection of the error function.
        lo, hi, target = -4.0, 4.0, (i + 0.5) / sizes
        for _ in range(40):
            mid = 0.5 * (lo + hi)
            lo, hi = (mid, hi) if 0.5 * (1 + math.erf(mid / math.sqrt(2))) < target else (lo, mid)
        r = radius * math.exp(sigma * lo)
        mean_area += math.pi * r * r / sizes
        brushes.append(Brush(r, edge))
    uniform = rng.uniform
    canvas = Canvas()
    stamp = canvas.stamp
    for _ in range(int(coverage * N * N / mean_area)):
        x, y = uniform() * N, uniform() * N
        if density is None or uniform() < density[int(y) * N + int(x)]:
            stamp(x, y, brushes[int(uniform() * sizes)])
    return canvas.field()


def draw_fibers(
    rng: Rng,
    canvas: Canvas,
    count: int,
    length: tuple[float, float],
    width: tuple[float, float],
    amp: tuple[float, float],
    angle: float = 0.0,
    spread: float = math.pi,
    curl: float = 0.0,
    skip: float = 0.0,
    edge: float = 1.0,
) -> None:
    """Draws tapered, gently curling strands. `curl` is the curvature noise per texel and `skip`
    the chance per ~20 texels of the strand lifting off (as real scratches do). Starting points
    follow the R2 low-discrepancy sequence, so strands never bunch up into bands."""
    uniform = rng.uniform
    widths = 5
    brushes = [
        Brush(0.5 * (width[0] + (width[1] - width[0]) * i / (widths - 1)), edge)
        for i in range(widths)
    ]
    for i in range(count):
        x = (i * 0.7548776662466927 % 1.0) * N + 24.0 * uniform()
        y = (i * 0.5698402909980532 % 1.0) * N + 24.0 * uniform()
        # Squared so that short strands dominate, as in real pulp and wear.
        n = int(length[0] + (length[1] - length[0]) * uniform() ** 2)
        a = angle + spread * (rng.gauss() if spread < 1.0 else uniform())
        brush = brushes[int(uniform() * widths)]
        strength = rng.range(*amp)
        bend = 0.0
        contact = 1.0
        target = 1.0
        for s in range(n):
            t = s / n
            if s % 20 == 0:
                if curl:
                    bend = 0.6 * bend + curl * rng.gauss()
                if skip:
                    target = 0.0 if uniform() < skip else rng.range(0.55, 1.0)
            contact += 0.2 * (target - contact)
            taper = min(1.0, 6.0 * t, 6.0 * (1.0 - t))
            canvas.stamp(x, y, brush, strength * taper * contact)
            a += bend
            x += math.cos(a)
            y += math.sin(a)


def scatter_specks(
    rng: Rng,
    canvas: Canvas,
    count: int,
    radius: tuple[float, float],
    amp: tuple[float, float],
    edge: float = 1.0,
    density: Field | None = None,
    power: float = 3.0,
) -> None:
    """Irregular specks (toner, dust, bark). `power` skews sizes towards the small end."""
    shapes = []
    for i in range(24):
        r = radius[0] + (radius[1] - radius[0]) * (i / 23) ** power
        shapes.append(Brush(r, edge, rng.range(1.0, 1.7), rng.range(0.0, math.pi)))
    uniform = rng.uniform
    for _ in range(count):
        x, y = uniform() * N, uniform() * N
        if density is None or uniform() < density[int(y) * N + int(x)]:
            shape = shapes[int(uniform() * 24)]
            strength = rng.range(*amp)
            canvas.stamp(x, y, shape, strength)
            # A smaller satellite on the rim breaks up the ellipse.
            if uniform() < 0.6:
                a = uniform() * TAU
                d = 0.9 * radius[0] + 0.5
                canvas.stamp(x + d * math.cos(a), y + d * math.sin(a), shapes[0], 0.7 * strength)


# ---------------------------------------------------------------------------
# Tone: exact mean/std without hard clipping
# ---------------------------------------------------------------------------

def to_u8(field: Field, mean: float, std: float) -> bytes:
    """Maps a field to 8 bits with the requested mean and std. The ends of the range are
    approached through a soft knee, so highlights and shadows roll off instead of clipping."""
    z = normalize(remove_low_frequencies(field))
    lo, hi = min(z), max(z)
    bins = 4096
    k = (bins - 1) / (hi - lo)
    index = [int((v - lo) * k + 0.5) for v in z]
    counts = [0] * bins
    for i in index:
        counts[i] += 1
    knee_lo = min(24.0, 0.5 * mean)
    knee_hi = 215.0
    room = 254.0 - knee_hi

    def curve(y: float) -> float:
        if y > knee_hi:
            return knee_hi + room * math.tanh((y - knee_hi) / room)
        if y < knee_lo:
            return knee_lo - (knee_lo - 1.0) * math.tanh((knee_lo - y) / (knee_lo - 1.0))
        return y

    scale, offset = std, mean
    table: list[float] = []
    for _ in range(200):
        table = [curve(offset + scale * (lo + i / k)) for i in range(bins)]
        m = sum(map(mul, table, counts)) / len(z)
        s = math.sqrt(sum(c * (t - m) ** 2 for c, t in zip(counts, table)) / len(z))
        if abs(m - mean) < 0.01 and abs(s - std) < 0.01:
            break
        scale *= 1.0 + 0.7 * (std / s - 1.0)
        offset += 0.8 * (mean - m)
    levels = [int(t + 0.5) for t in table]
    return bytes([levels[i] for i in index])


# ---------------------------------------------------------------------------
# Materials
# ---------------------------------------------------------------------------

def paper_cotton_rag(rng: Rng) -> Field:
    """Cold-pressed cotton: pebbly felt marks, matted fibres, raking light."""
    pebble, tooth = spectral_pair(rng, lambda x, y: band(40, 0.9)(x, y) + 0.25 * band(170, 0.9)(x, y))
    # Felt leaves rounded bumps separated by narrow valleys.
    bumps = blur([-math.exp(-0.9 * abs(v)) for v in pebble], 1.6)
    canvas = Canvas()
    draw_fibers(rng, canvas, 7000, (24, 150), (1.0, 2.2), (0.3, 1.0), curl=0.016)
    draw_fibers(rng, canvas, 2600, (40, 190), (1.2, 2.6), (0.3, 1.0), spread=0.35, curl=0.010)
    fibers = normalize([math.tanh(0.5 * v) for v in canvas.field()])
    height = mix((1.0, normalize(bumps)), (0.62, blur(fibers, 0.8)), (0.30, tooth))
    return mix((1.0, normalize(relief(height))), (0.55, normalize(height)), (0.20, fibers))


def paper_baryta_tooth(rng: Rng) -> Field:
    """Glossy gelatin over baryta: a fine, smooth pearl stipple with soft glints."""
    peel, _ = spectral_pair(rng, lambda x, y: band(62, 1.0)(x, y) + 0.45 * band(150, 0.7)(x, y))
    # The coating buries the paper fibres, so they only show as faint, wide swellings.
    canvas = Canvas()
    draw_fibers(rng, canvas, 3000, (40, 170), (3.0, 6.0), (0.4, 1.0), spread=0.5, curl=0.008, edge=4.0)
    # Bubbles in the baryta leave shallow round pits.
    pits = scatter_grains(rng, 0.45, 2.6, 0.30, edge=3.0)
    height = mix((1.0, peel), (0.55, normalize(canvas.field())), (-0.38, normalize(pits)))
    lit = normalize(relief(height))
    # The specular side of each bump is brighter than its shadow is dark.
    glint = normalize([math.exp(0.28 * v) for v in lit])
    return mix((1.0, glint), (0.35, normalize(height)))


def paper_mottled_pulp(rng: Rng) -> Field:
    """Handmade sheet: cloudy flocs, long bast fibres and flecks of bark."""
    cloud, curd = spectral_pair(rng, lambda x, y: band(12, 0.8)(x, y) + 0.7 * band(36, 1.0)(x, y))
    fuzz, _ = spectral_pair(rng, lambda x, y: band(75, 1.0)(x, y) + 0.8 * band(220, 0.8)(x, y))
    # Pulp settles in curds: soft-edged lumps of even density, with no single dominant cloud.
    flocs = [math.tanh(0.5 * (c + 0.5 * d + 0.4 * abs(d))) for c, d in zip(cloud, curd)]
    light = Canvas()
    draw_fibers(rng, light, 700, (90, 420), (1.2, 3.0), (0.4, 1.1), curl=0.006, edge=1.4)
    draw_fibers(rng, light, 6000, (16, 80), (0.9, 1.8), (0.15, 0.5), curl=0.02)
    dark = Canvas()
    draw_fibers(rng, dark, 130, (30, 200), (1.0, 2.0), (0.3, 0.8), curl=0.012)
    scatter_specks(rng, dark, 700, (0.7, 3.0), (0.4, 1.1), edge=1.4)
    strands = [math.tanh(v) for v in light.field()]
    specks = [math.tanh(v) for v in dark.field()]
    lit = normalize(relief(mix((1.0, strands), (0.35, fuzz))))
    return mix((0.85, normalize(flocs)), (0.5, fuzz), (1.2, strands), (-2.2, specks), (0.45, lit))


def paper_laid_vertical(rng: Rng) -> Field:
    """Laid paper: 96 vertical wire marks crossed by 4 chain lines, softened by the pulp."""
    lines, chains = 96, 4
    wobble, floc = spectral_pair(rng, lambda x, y: band(12, 0.9)(x, y) + 0.12 * band(60, 0.8)(x, y))
    ink, tooth = spectral_pair(rng, lambda x, y: band(30, 0.9)(x, y) + 0.7 * band(170, 0.9)(x, y))
    canvas = Canvas()
    draw_fibers(rng, canvas, 5200, (20, 120), (0.8, 1.7), (0.3, 1.0), curl=0.012)
    fibers = normalize([math.tanh(0.8 * v) for v in canvas.field()])
    # Each wire sits slightly off pitch and presses with its own weight.
    offset = [0.10 * rng.gauss() for _ in range(lines)]
    weight = [rng.range(0.7, 1.0) for _ in range(lines)]
    pitch = N / chains
    out: Field = []
    for y in range(N):
        d = (y + 0.5) % pitch - 0.5 * pitch
        for x in range(N):
            i = y * N + x
            p = lines * (x + 0.5 + 0.35 * wobble[i]) / N
            line = int(p) % lines
            groove = 0.5 + 0.5 * math.cos(TAU * (p - int(p) - 0.5 + offset[line]))
            dc = d + 0.7 * floc[i]
            # The chain wire presses a line and lifts the laid wires beside it.
            chain = math.exp(-((dc / 2.6) ** 2)) - 0.55 * math.exp(-(((dc - 6.0) / 3.5) ** 2))
            fade = 1.0 - 0.55 * math.exp(-((dc / 11.0) ** 2))
            out.append(1.25 * groove**1.5 * weight[line] * fade * (1.0 + 0.24 * ink[i]) + 0.95 * chain)
    return mix((1.0, normalize(out)), (0.34, fibers), (0.16, floc), (0.26, tooth))


def fiber_brushed_horizontal(rng: Rng) -> Field:
    """Combed strands: thousands of nearly parallel hairlines, a few catching the light."""
    canvas = Canvas()
    draw_fibers(rng, canvas, 5200, (90, 620), (0.8, 1.8), (0.15, 0.7), spread=0.012, curl=0.0005)
    draw_fibers(rng, canvas, 900, (120, 700), (0.8, 2.0), (0.6, 1.6), spread=0.014, curl=0.0003)
    draw_fibers(rng, canvas, 420, (20, 90), (0.8, 1.4), (0.4, 1.1), spread=0.16, curl=0.006)
    strands = canvas.field()
    tooth, _ = spectral_pair(rng, band(170, 0.9, stretch_x=4.0))
    body = normalize([math.log1p(max(v, 0.0)) for v in strands])
    shade = normalize([a - b for a, b in zip(strands, roll(strands, 0, 1))])
    return [math.exp(0.42 * v) for v in mix((1.0, body), (0.35, shade), (0.30, tooth))]


def fiber_ribbed_micro(rng: Rng) -> Field:
    """Fine corduroy: 112 rounded vertical ribs with a woven nap and stray bright lint."""
    ribs = 112
    wobble, nap = spectral_pair(rng, lambda x, y: band(20, 0.8, 0.7)(x, y) + 0.35 * band(200, 0.7)(x, y))
    weight = [rng.range(0.80, 1.0) for _ in range(ribs)]
    phase = [int(rng.uniform() * 64) for _ in range(ribs)]
    out: Field = []
    for y in range(N):
        for x in range(N):
            i = y * N + x
            p = ribs * (x + 0.5 + 0.75 * wobble[i]) / N
            rib = int(p) % ribs
            t = 2.0 * (p - int(p)) - 1.0
            # Round profile lit from the left, crossed by a fine slanted yarn twist.
            body = math.sqrt(max(0.0, 1.0 - t * t))
            twist = 0.5 + 0.5 * math.cos(TAU * (128 * y / N + 0.35 * t + phase[rib] / 64))
            out.append(body * weight[rib] * (1.0 - 0.32 * t) * (0.72 + 0.28 * twist))
    lint = Canvas()
    draw_fibers(rng, lint, 420, (6, 34), (0.9, 1.8), (0.3, 0.9), curl=0.04)
    base = mix((1.0, normalize(out)), (0.30, nap))
    return [math.exp(0.40 * v) + 2.2 * f for v, f in zip(base, lint.field())]


def grain_fine_35mm(rng: Rng) -> Field:
    """Slow 35mm stock: small, even, crisp silver grains (~10 um clumps at 6 um per texel)."""
    fine = scatter_grains(rng, 1.1, 0.95, 0.28, edge=1.1)
    clumps = scatter_grains(rng, 0.35, 1.45, 0.25, edge=1.3)
    return [(a + b) ** 0.9 for a, b in zip(fine, clumps)]


def grain_high_iso(rng: Rng) -> Field:
    """Pushed colour negative: large overlapping dye clouds with bright, separated cores."""
    cluster, _ = spectral_pair(rng, band(110, 0.7))
    density = [1.0 / (1.0 + math.exp(-1.3 * v)) for v in cluster]
    clouds = scatter_grains(rng, 0.85, 1.55, 0.30, edge=1.5, density=density)
    fine = scatter_grains(rng, 0.6, 0.85, 0.25, edge=1.0)
    return [(a + 0.5 * b) ** 1.15 for a, b in zip(clouds, fine)]


def grain_velvet_matte(rng: Rng) -> Field:
    """Matte lacquer: a soft, dense nap with tiny scattered glints from the matting beads."""
    nap, _ = spectral_pair(rng, band(120, 1.0))
    beads = scatter_grains(rng, 0.30, 1.35, 0.35, edge=1.9)
    return mix((1.0, normalize(relief(nap))), (0.9, normalize(beads)))


def grain_heavy_emulsion(rng: Rng) -> Field:
    """Coarse push-processed silver: grains gather into chains and leave open voids."""
    cluster, fold = spectral_pair(rng, band(85, 0.55))
    density = [1.0 / (1.0 + math.exp(-2.6 * (v + 0.4 * w))) for v, w in zip(cluster, fold)]
    silver = scatter_grains(rng, 1.5, 1.55, 0.40, edge=1.0, density=density)
    fine = scatter_grains(rng, 0.7, 0.9, 0.3, edge=1.0)
    return [1.0 - math.exp(-0.30 * a - 0.20 * b) for a, b in zip(silver, fine)]


def grit_xerox_reticulation(rng: Rng) -> Field:
    """Reticulated gelatin: silver and toner collect along a network of wrinkles."""
    wrinkle, patch = spectral_pair(rng, band(34, 0.38))
    wx, wy = spectral_pair(rng, band(80, 0.7))
    wrinkle = warp(wrinkle, wx, wy, 2.2)
    # Zero crossings of a narrow-band field form the closed, worm-like cells of real reticulation.
    # Dividing by the gradient gives every wrinkle the same width in texels.
    slope_x = [0.5 * (b - a) for a, b in zip(roll(wrinkle, -1, 0), roll(wrinkle, 1, 0))]
    slope_y = [0.5 * (b - a) for a, b in zip(roll(wrinkle, 0, -1), roll(wrinkle, 0, 1))]
    ridge = [
        math.exp(-(v * v) / (3.2 * (gx * gx + gy * gy) + 1e-4))
        for v, gx, gy in zip(wrinkle, slope_x, slope_y)
    ]
    density = [min(1.0, 0.035 + r * (0.8 + 0.2 * math.tanh(p))) for r, p in zip(ridge, patch)]
    toner = scatter_grains(rng, 5.0, 0.95, 0.35, edge=0.9, density=density)
    specks = Canvas()
    scatter_specks(rng, specks, 9000, (0.6, 1.9), (0.5, 1.6), density=density)
    scatter_specks(rng, specks, 1500, (0.6, 2.2), (0.5, 1.5), power=5.0)
    return [
        1.0 - math.exp(-0.34 * t) + 0.75 * math.tanh(s) + 0.12 * r
        for t, s, r in zip(toner, specks.field(), ridge)
    ]


def grit_scratched_print(rng: Rng) -> Field:
    """A handled print: hairline scratches that skip, scuffed patches, chips and dust."""
    scuff, tone = spectral_pair(rng, lambda x, y: band(16, 0.7)(x, y) + 0.4 * band(70, 0.8)(x, y))
    light = Canvas()
    draw_fibers(rng, light, 3000, (40, 420), (0.7, 1.3), (0.10, 0.45), spread=0.07, curl=0.0012, skip=0.25)
    draw_fibers(rng, light, 330, (60, 520), (0.9, 1.7), (0.6, 1.3), spread=0.09, curl=0.0016, skip=0.30)
    draw_fibers(rng, light, 90, (40, 260), (0.8, 1.5), (0.3, 0.9), curl=0.0025, skip=0.30)
    draw_fibers(rng, light, 34, (120, 480), (1.6, 3.0), (0.9, 1.5), spread=0.08, curl=0.0012, skip=0.35)
    scatter_specks(rng, light, 1900, (0.5, 2.0), (0.3, 1.3), power=6.0)
    dark = Canvas()
    draw_fibers(rng, dark, 520, (40, 380), (0.8, 1.7), (0.25, 0.8), spread=0.08, curl=0.0015, skip=0.30)
    scatter_specks(rng, dark, 1300, (0.5, 2.0), (0.3, 0.9), power=5.0)
    grain = normalize(scatter_grains(rng, 1.0, 1.0, 0.3))
    # Scuffs: fine abrasion that only shows on the raised patches of the print.
    abrasion = Canvas()
    patch = [1.0 / (1.0 + math.exp(-3.0 * (v - 0.7))) for v in scuff]
    scatter_specks(rng, abrasion, 60000, (0.6, 1.3), (0.3, 1.0), density=patch)
    return [
        0.22 * g + 0.16 * t + 2.6 * math.tanh(a) - 1.3 * math.tanh(d) + 0.75 * math.tanh(b)
        for g, t, a, d, b in zip(grain, tone, light.field(), dark.field(), abrasion.field())
    ]


def base_organic_grain(rng: Rng) -> Field:
    """Neutral grain: silver minus an independent layer, so it lightens and darkens equally."""
    a = scatter_grains(rng, 0.9, 1.35, 0.33, edge=1.3)
    b = scatter_grains(rng, 0.9, 1.35, 0.33, edge=1.3)
    c, _ = spectral_pair(rng, band(260, 0.7))
    return mix((1.0, normalize([x - y for x, y in zip(a, b)])), (0.35, c))


def base_halftone_screen(rng: Rng) -> Field:
    """45 degree AM screen: separate round dots with ink gain, uneven size and ragged rims."""
    cells = 56  # screen periods per tile along each diagonal axis
    tone, rag = spectral_pair(rng, lambda x, y: band(18, 0.8)(x, y))
    paper, edge = spectral_pair(rng, band(190, 0.8))
    jitter = {}
    for i in range(2 * cells):
        for j in range(2 * cells):
            jitter[i, j] = (0.018 * rng.gauss(), 0.028 * rng.gauss(), 0.028 * rng.gauss(), rng.range(0.88, 1.0))
    out: Field = []
    for y in range(N):
        for x in range(N):
            i = y * N + x
            p = cells * (x + y + 1) / N
            q = cells * (x - y) / N + cells
            ip, iq = int(p), int(q)
            # Key by dot centre so the jitter wraps with the tile.
            size, ox, oy, ink = jitter[(ip + iq) % (2 * cells), (ip - iq) % (2 * cells)]
            r = math.hypot(p - ip - 0.5 + ox, q - iq - 0.5 + oy)
            radius = 0.355 + size + 0.018 * tone[i] + 0.016 * edge[i]
            cover = 0.5 - 0.5 * math.tanh((r - radius) / 0.055)
            # Ink squeezes out to a darker rim, as in letterpress and offset dots.
            rim = 0.14 * math.exp(-(((r - radius + 0.06) / 0.07) ** 2))
            out.append(-cover * ink * (1.0 + rim) + 0.045 * paper[i] + 0.02 * rag[i])
    return out


# ---------------------------------------------------------------------------
# Contract: ids, filenames and mean/std mirrored by `BUILTIN_TEXTURE_SPECS` in
# crates/core/src/textures.rs. `tile_span` is the recommended tile size as a fraction of the
# photo's short edge at scale 1.
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class TextureSpec:
    generator: Callable[[Rng], Field]
    category: str
    mean: float
    std: float
    tile_span: float
    description: str

    @property
    def id(self) -> str:
        return self.generator.__name__

    @property
    def filename(self) -> str:
        return f"{self.id}.png"


TEXTURE_SPECS: tuple[TextureSpec, ...] = (
    TextureSpec(paper_cotton_rag, "paper", 180, 24, 0.40,
                "Bright cold-pressed cotton rag with pebbled felt marks and matted fibres"),
    TextureSpec(paper_baryta_tooth, "paper", 102, 16, 0.30,
                "Silver-gelatin baryta surface with a fine, smooth pearl stipple"),
    TextureSpec(paper_mottled_pulp, "paper", 100, 17, 0.50,
                "Handmade paper with cloudy pulp flocs, long bast fibres and bark flecks"),
    TextureSpec(paper_laid_vertical, "paper", 36, 12, 0.45,
                "Laid paper with vertical wire marks crossed by widely spaced chain lines"),
    TextureSpec(fiber_brushed_horizontal, "fiber", 40, 15, 0.40,
                "Combed horizontal fibres with crisp individual hairlines"),
    TextureSpec(fiber_ribbed_micro, "fiber", 24, 14, 0.35,
                "Fine vertical ribbed cloth with a twisted yarn and sparse bright lint"),
    TextureSpec(grain_fine_35mm, "grain", 26, 12, 0.25,
                "Fine, even 35mm silver grain on a dark base"),
    TextureSpec(grain_high_iso, "grain", 42, 24, 0.28,
                "Pushed high-ISO colour negative grain with overlapping dye clouds"),
    TextureSpec(grain_velvet_matte, "grain", 26, 9, 0.30,
                "Soft matte lacquer nap with tiny scattered glints"),
    TextureSpec(grain_heavy_emulsion, "grain", 60, 28, 0.33,
                "Coarse silver grain gathered into clumps with open voids"),
    TextureSpec(grit_xerox_reticulation, "grit", 44, 38, 0.40,
                "Reticulated emulsion: toner and silver collected along a network of wrinkles"),
    TextureSpec(grit_scratched_print, "grit", 82, 42, 0.50,
                "Handled print with skipping horizontal hairline scratches, scuffs, chips and dust"),
    TextureSpec(base_organic_grain, "base", 128, 20, 0.28,
                "Neutral 50% grey film grain that lightens and darkens equally"),
    TextureSpec(base_halftone_screen, "base", 128, 32, 0.30,
                "Neutral 50% grey 45 degree halftone of round, slightly uneven ink dots"),
)


# ---------------------------------------------------------------------------
# 8-bit grayscale PNG
# ---------------------------------------------------------------------------

def _paeth(a: int, b: int, c: int) -> int:
    pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
    return a if pa <= pb and pa <= pc else b if pb <= pc else c


def encode_gray8_png(pixels: bytes, width: int, height: int) -> bytes:
    """Encodes with whichever single row filter compresses best."""
    rows = [pixels[y * width : (y + 1) * width] for y in range(height)]
    above = [bytes(width)] + rows[:-1]
    predictors: tuple[Callable[[bytes, bytes], Iterable[int]], ...] = (
        lambda row, up: bytes(width),
        lambda row, up: b"\0" + row[:-1],
        lambda row, up: up,
        lambda row, up: [(a + b) >> 1 for a, b in zip(b"\0" + row, up)],
        lambda row, up: map(_paeth, b"\0" + row[:-1], up, b"\0" + up[:-1]),
    )
    candidates = []
    for kind, predict in enumerate(predictors):
        raw = b"".join(
            bytes([kind]) + bytes([(v - p) & 0xFF for v, p in zip(row, predict(row, up))])
            for row, up in zip(rows, above)
        )
        candidates.append(zlib.compress(raw, 9))

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    return b"".join((
        b"\x89PNG\r\n\x1a\n",
        chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)),
        chunk(b"tEXt", b"Software\0Darkrune scripts/generate_textures.py"),
        chunk(b"tEXt", b"License\0MIT"),
        chunk(b"IDAT", min(candidates, key=len)),
        chunk(b"IEND", b""),
    ))


def decode_gray8_png(png: bytes) -> tuple[int, int, bytes]:
    """Strictly decodes an 8-bit, non-interlaced grayscale PNG, checking every CRC."""
    if png[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("invalid PNG signature")
    pos, width, height, idat = 8, 0, 0, b""
    while pos < len(png):
        (length,) = struct.unpack(">I", png[pos : pos + 4])
        tag, data = png[pos + 4 : pos + 8], png[pos + 8 : pos + 8 + length]
        (crc,) = struct.unpack(">I", png[pos + 8 + length : pos + 12 + length])
        if crc != zlib.crc32(tag + data):
            raise ValueError(f"CRC mismatch in chunk {tag!r}")
        pos += 12 + length
        if tag == b"IHDR":
            width, height, *layout = struct.unpack(">IIBBBBB", data)
            if layout != [8, 0, 0, 0, 0]:
                raise ValueError(f"expected plain 8-bit grayscale, got {layout}")
        elif tag == b"IDAT":
            idat += data
    raw = zlib.decompress(idat)
    if len(raw) != height * (width + 1):
        raise ValueError("unexpected decompressed size")
    out = bytearray()
    up = bytes(width)
    for y in range(height):
        kind = raw[y * (width + 1)]
        src = raw[y * (width + 1) + 1 : (y + 1) * (width + 1)]
        if kind == 0:
            row = src
        elif kind == 1:
            row = bytes(accumulate(src, lambda a, v: (a + v) & 0xFF))
        elif kind == 2:
            row = bytes([(v + b) & 0xFF for v, b in zip(src, up)])
        elif kind in (3, 4):
            cur = bytearray()
            a = c = 0
            for v, b in zip(src, up):
                a = (v + ((a + b) >> 1 if kind == 3 else _paeth(a, b, c))) & 0xFF
                c = b
                cur.append(a)
            row = bytes(cur)
        else:
            raise ValueError(f"unknown PNG filter {kind}")
        out += row
        up = row
    return width, height, bytes(out)


# ---------------------------------------------------------------------------
# Verification
# ---------------------------------------------------------------------------

def low_frequency_share(pixels: bytes) -> float:
    """Share of the tile's variance in modes below `LOW_FREQ_CUTOFF` cycles per tile."""
    before = normalize(list(pixels))
    after = remove_low_frequencies(before)
    return max(0.0, 1.0 - sum(v * v for v in after) / len(after))


def analyze_tile(pixels: bytes) -> dict[str, float | int]:
    mean = sum(pixels) / len(pixels)
    var = sum((p - mean) ** 2 for p in pixels) / len(pixels)
    rows = [pixels[r : r + N] for r in range(0, N * N, N)]
    columns = [bytes(c) for c in zip(*rows)]

    def seam(lines: list[bytes]) -> tuple[float, float, float]:
        """Wrap gradient against interior gradients: (ratio, z-score, mean interior gradient)."""
        diffs = [
            sum(map(abs, map(sub, a, b))) / N for a, b in zip(lines, lines[1:] + lines[:1])
        ]
        inner = diffs[:-1]
        m = sum(inner) / len(inner)
        sd = math.sqrt(sum((d - m) ** 2 for d in inner) / len(inner))
        return diffs[-1] / m, (diffs[-1] - m) / max(sd, 1e-9), m

    ratio_x, z_x, grad_x = seam(columns)
    ratio_y, z_y, grad_y = seam(rows)
    return {
        "mean": round(mean, 3),
        "std": round(math.sqrt(var), 3),
        "min": min(pixels),
        "max": max(pixels),
        "kurtosis": round(sum((p - mean) ** 4 for p in pixels) / len(pixels) / var**2, 3),
        "clipped_share": round((pixels.count(0) + pixels.count(255)) / len(pixels), 6),
        "low_freq_share": round(low_frequency_share(pixels), 6),
        "seam_ratio_x": round(ratio_x, 4),
        "seam_ratio_y": round(ratio_y, 4),
        "seam_z_x": round(z_x, 3),
        "seam_z_y": round(z_y, 3),
        "grad_xy_ratio": round(grad_x / grad_y, 4),
    }


def _generate(job: tuple[int, str]) -> None:
    index, out_dir = job
    spec = TEXTURE_SPECS[index]
    started = time.perf_counter()
    pixels = to_u8(spec.generator(Rng(spec.id)), spec.mean, spec.std)
    (Path(out_dir) / spec.filename).write_bytes(encode_gray8_png(pixels, N, N))
    print(f"  {spec.id} ({time.perf_counter() - started:.1f}s)", flush=True)


def _verify(job: tuple[int, str]) -> tuple[dict[str, object], list[str]]:
    """Measures one file on disk and returns its manifest entry plus any contract violations."""
    index, out_dir = job
    spec = TEXTURE_SPECS[index]
    path = Path(out_dir) / spec.filename
    if not path.is_file():
        return {}, [f"missing texture file: {path}"]
    raw = path.read_bytes()
    width, height, pixels = decode_gray8_png(raw)
    if (width, height) != (N, N):
        return {}, [f"{spec.id}: size {width}x{height}, expected {N}x{N}"]
    stats = analyze_tile(pixels)
    checks = (
        (abs(stats["mean"] - spec.mean) <= 0.6, f"mean {stats['mean']} != {spec.mean}"),
        (abs(stats["std"] - spec.std) <= 0.6, f"std {stats['std']} != {spec.std}"),
        (stats["std"] >= MIN_STD, f"std {stats['std']} is nearly flat (minimum {MIN_STD})"),
        (abs(stats["seam_z_x"]) <= MAX_SEAM_Z, f"visible X seam (z {stats['seam_z_x']})"),
        (abs(stats["seam_z_y"]) <= MAX_SEAM_Z, f"visible Y seam (z {stats['seam_z_y']})"),
        (stats["low_freq_share"] <= MAX_LOW_FREQ_SHARE,
         f"low-frequency share {stats['low_freq_share']} will show tiling"),
        (stats["clipped_share"] <= MAX_CLIPPED_SHARE, f"{stats['clipped_share']:.2%} clipped"),
    )
    entry = {
        "id": spec.id,
        "filename": spec.filename,
        "category": spec.category,
        "description": spec.description,
        "tile_span": spec.tile_span,
        "width": width,
        "height": height,
        **stats,
        "bytes": len(raw),
        "sha256": hashlib.sha256(raw).hexdigest(),
        "license": "MIT",
    }
    return entry, [f"{spec.id}: {message}" for ok, message in checks if not ok]


def build_manifest(entries: list[dict[str, object]]) -> dict[str, object]:
    return {
        "schema_version": 2,
        "license": "MIT",
        "tile_size": TILE_SIZE,
        "format": "R8Unorm",
        "generator": "scripts/generate_textures.py",
        "total_bytes": sum(int(e["bytes"]) for e in entries),
        "textures": entries,
    }


def same_manifest(a: object, b: object) -> bool:
    """Equality that tolerates last-digit differences between platforms' math libraries."""
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(same_manifest(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(map(same_manifest, a, b))
    if isinstance(a, float) and isinstance(b, (int, float)):
        return math.isclose(a, b, abs_tol=2e-3)
    return a == b


def print_summary(entries: list[dict[str, object]]) -> None:
    print(f"{'id':<26}{'mean':>7}{'std':>7}{'min':>5}{'max':>5}{'kurt':>7}{'low%':>7}"
          f"{'clip%':>7}{'seamX':>7}{'seamY':>7}{'span':>6}{'KiB':>7}")
    for e in entries:
        print(f"{e['id']:<26}{e['mean']:>7.1f}{e['std']:>7.1f}{e['min']:>5}{e['max']:>5}"
              f"{e['kurtosis']:>7.2f}{100 * e['low_freq_share']:>7.3f}{100 * e['clipped_share']:>7.3f}"
              f"{e['seam_ratio_x']:>7.3f}{e['seam_ratio_y']:>7.3f}{e['tile_span']:>6.2f}"
              f"{e['bytes'] / 1024:>7.0f}")
    total = sum(int(e["bytes"]) for e in entries)
    print(f"{len(entries)} tiles, {total / 2**20:.2f} MiB of {MAX_TOTAL_BYTES / 2**20:.0f} MiB")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out-dir", type=Path,
                        default=Path(__file__).resolve().parent.parent / "assets" / "textures")
    parser.add_argument("--workers", type=int, default=min(os.cpu_count() or 4, 8))
    parser.add_argument("--verify-only", action="store_true",
                        help="check the files and manifest on disk without regenerating")
    parser.add_argument("--only", default="", help="comma-separated ids to regenerate")
    args = parser.parse_args()
    args.out_dir.mkdir(parents=True, exist_ok=True)
    manifest_path = args.out_dir / "manifest.json"
    ids = [s.id for s in TEXTURE_SPECS]
    wanted = args.only.split(",") if args.only else ids
    if unknown := set(wanted) - set(ids):
        parser.error(f"unknown texture ids: {', '.join(sorted(unknown))}")

    started = time.perf_counter()
    jobs = [(i, str(args.out_dir)) for i in range(len(TEXTURE_SPECS))]
    with mp.Pool(max(1, args.workers)) as pool:
        if not args.verify_only:
            todo = [job for job, texture_id in zip(jobs, ids) if texture_id in wanted]
            pool.map(_generate, todo, chunksize=1)
        results = pool.map(_verify, jobs, chunksize=1)

    entries = [entry for entry, _ in results if entry]
    errors = [e for _, messages in results for e in messages]
    print_summary(entries)
    manifest = build_manifest(entries)
    if manifest["total_bytes"] > MAX_TOTAL_BYTES:
        errors.append(f"{manifest['total_bytes']} bytes exceeds the {MAX_TOTAL_BYTES} byte budget")
    if args.verify_only:
        if not manifest_path.is_file() or not same_manifest(
            manifest, json.loads(manifest_path.read_text("utf-8"))
        ):
            errors.append(f"{manifest_path} does not match the files on disk")
    elif not errors:
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    for e in errors:
        print(f"ERROR: {e}", file=sys.stderr)
    if errors:
        raise SystemExit(1)
    print(f"Verification passed in {time.perf_counter() - started:.1f}s.")


if __name__ == "__main__":
    main()
