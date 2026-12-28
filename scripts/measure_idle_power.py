#!/usr/bin/env python3
"""Measure what Darkrune costs while its window is open and nothing is happening.

    cargo build --release -p darkrune
    scripts/measure_idle_power.py                 # about a minute, exits 1 above a limit
    scripts/measure_idle_power.py --scenes default,crop --sample 10

Each scene opens in a real window (always with --scene, so saved settings and photos are never
touched), settles, and is then sampled for GPU time, CPU time, wakeups and drawn frames. A last run
moves the pointer over the photograph, where almost every frame must reuse the finished picture.

A window that is covered or off screen draws nothing whatever the app does, so a run whose window
was not visible proves nothing: it is reported as UNSEEN and the script exits 2. Leave the window
alone while it runs, and close other heavy GPU work for steadier numbers. macOS only, no sudo.
"""

import argparse
import ctypes
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCENES = "default,creative-stack,ambient-studio,workspace-edit"
STATS = re.compile(r"darkrune-frame frames=(\d+) lit=(\d+) photo=(\d+) emission=(\d+)")

# Prints "<visible fraction> <width> <height>" for a process's largest window, front to back.
VISIBLE_JS = """
ObjC.import('CoreGraphics');
function run(argv) {
  const pid = +argv[0], above = [];
  const list = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(17, 0)));
  const s = $.CGDisplayBounds($.CGMainDisplayID());
  for (const w of list) {
    if (w.kCGWindowLayer !== 0) continue;
    const b = w.kCGWindowBounds;
    if (w.kCGWindowOwnerPID === pid && b.Width > 300) {
      let seen = 0;
      for (let i = 0; i < 900; i++) {
        const x = b.X + (i % 30 + 0.5) * b.Width / 30, y = b.Y + (Math.floor(i / 30) + 0.5) * b.Height / 30;
        const inside = r => x >= r.X && x < r.X + r.Width && y >= r.Y && y < r.Y + r.Height;
        const onScreen = x >= s.origin.x && y >= s.origin.y && x < s.origin.x + s.size.width && y < s.origin.y + s.size.height;
        if (onScreen && !above.some(inside)) seen++;
      }
      return [(seen / 900).toFixed(2), b.Width, b.Height].join(' ');
    }
    if (w.kCGWindowAlpha > 0.5) above.push(b);
  }
  return '0 0 0';
}
"""


def visible(pid):
    out = subprocess.run(
        ["osascript", "-l", "JavaScript", "-e", VISIBLE_JS, str(pid)],
        capture_output=True,
        text=True,
    ).stdout.split()
    return (float(out[0]), int(out[1]), int(out[2])) if len(out) == 3 else (0.0, 0, 0)


def gpu_ms(pid):
    """This process's own GPU time so far, from its Metal clients in the IO registry."""
    out = subprocess.run(
        ["ioreg", "-r", "-c", "AGXDeviceUserClient", "-l", "-w0"], capture_output=True, text=True
    ).stdout
    blocks = [b for b in out.split("+-o ")[1:] if f'"pid {pid},' in b]
    return sum(int(n) for b in blocks for n in re.findall(r'"accumulatedGPUTime"=(\d+)', b)) / 1e6


class Usage(ctypes.Structure):
    """rusage_info_v0"""

    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (n, ctypes.c_uint64)
        for n in "user system idle_wakeups interrupt_wakeups pageins wired resident footprint start exit".split()
    ]


LIBC = ctypes.CDLL(None)


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


def usage(pid):
    """(CPU ms, wakeups, footprint MB) so far."""
    u, tb = Usage(), Timebase()
    if LIBC.proc_pid_rusage(pid, 0, ctypes.byref(u)) != 0:
        return 0.0, 0, 0.0
    LIBC.mach_timebase_info(ctypes.byref(tb))
    cpu = (u.user + u.system) * tb.numer / tb.denom / 1e6
    return cpu, u.idle_wakeups + u.interrupt_wakeups, u.footprint / 1e6


def measure(binary, scene, settle, sample, script=None):
    args = [binary, "--scene", scene] + (["--window-script", script] if script else [])
    env = {**os.environ, "DARKRUNE_FRAME_STATS": "1"}
    with tempfile.NamedTemporaryFile("r", suffix=".log") as log, open(log.name, "w") as err:

        def frames():
            log.seek(0)
            rows = STATS.findall(log.read())
            return [int(n) for n in rows[-1]] if rows else [0, 0, 0, 0]

        app = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=err, env=env)
        try:
            time.sleep(settle)
            if app.poll() is not None:
                log.seek(0)
                sys.exit(f"{scene}: exited early\n{log.read()[-800:]}")
            seen0 = visible(app.pid)[0]
            f0, g0, (c0, w0, _), t0 = frames(), gpu_ms(app.pid), usage(app.pid), time.time()
            time.sleep(sample)
            f1, g1, (c1, w1, mem), t1 = frames(), gpu_ms(app.pid), usage(app.pid), time.time()
            seen1, w, h = visible(app.pid)
        finally:
            app.terminate()
            try:
                app.wait(5)
            except subprocess.TimeoutExpired:
                app.kill()
    dt = t1 - t0
    drawn, lit, photo = (b - a for a, b in zip(f0[:3], f1[:3]))
    return {
        "scene": scene,
        "gpu": (g1 - g0) / dt,
        "cpu": (c1 - c0) / dt,
        "wakeups": (w1 - w0) / dt,
        "fps": drawn / dt,
        "drawn": drawn,
        # Frames that redrew the photograph and chrome instead of reusing them.
        "full": max(lit, photo),
        "gpu_frame": (g1 - g0) / drawn if drawn else 0.0,
        "mem": mem,
        "seen": min(seen0, seen1),
        "window": f"{w}x{h}",
    }


def pointer_script(path):
    """The pointer circling over the photograph for longer than any sample."""
    events = [
        {
            "t": 2.0 + i / 120,
            "type": "move",
            "x": 870 + 180 * math.cos(i / 40),
            "y": 440 + 180 * math.sin(i / 40),
        }
        for i in range(120 * 30)
    ]
    with open(path, "w") as f:
        json.dump(events, f)


def main():
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("--bin", default=os.path.join(ROOT, "target/release/darkrune"))
    p.add_argument("--scenes", default=SCENES, help=f"comma separated (default: {SCENES})")
    p.add_argument("--settle", type=float, default=6.0, help="seconds before sampling")
    p.add_argument("--sample", type=float, default=5.0, help="seconds sampled")
    p.add_argument("--max-gpu", type=float, default=1.0, help="GPU ms per second at rest")
    p.add_argument("--max-cpu", type=float, default=5.0, help="CPU ms per second at rest")
    p.add_argument("--max-full", type=float, default=0.1, help="share of pointer frames redrawn")
    p.add_argument("--json", action="store_true", help="print one JSON object per run instead")
    a = p.parse_args()
    if sys.platform != "darwin":
        sys.exit("macOS only")
    if not os.path.exists(a.bin):
        sys.exit(f"{a.bin} not found: run cargo build --release -p darkrune")

    failed = unseen = False
    with tempfile.TemporaryDirectory() as tmp:
        script = os.path.join(tmp, "pointer.json")
        pointer_script(script)
        runs = [(s, None) for s in a.scenes.split(",") if s] + [("default", script)]
        if not a.json:
            print(f"{'scene':<24}{'GPU ms/s':>9}{'CPU ms/s':>9}{'wakes/s':>9}{'fps':>6}"
                  f"{'GPU/frame':>10}{'MB':>6}  {'window':<10} result")
        for scene, moving in runs:
            r = measure(a.bin, scene, a.settle, a.sample, moving)
            if moving:
                r["scene"] += " + pointer"
                ok = r["drawn"] > 0 and r["full"] <= a.max_full * r["drawn"]
            else:
                ok = r["gpu"] <= a.max_gpu and r["cpu"] <= a.max_cpu
            hidden = r["seen"] < 0.5
            r["result"] = "UNSEEN" if hidden else "ok" if ok else "OVER"
            failed |= not ok and not hidden
            unseen |= hidden
            if a.json:
                print(json.dumps(r), flush=True)
            else:
                print(f"{r['scene']:<24}{r['gpu']:9.2f}{r['cpu']:9.2f}{r['wakeups']:9.1f}{r['fps']:6.1f}"
                      f"{r['gpu_frame']:8.2f}ms{r['mem']:6.0f}  {r['window']:<10} {r['result']}", flush=True)
    sys.exit(1 if failed else 2 if unseen else 0)


if __name__ == "__main__":
    main()
