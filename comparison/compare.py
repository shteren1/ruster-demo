#!/usr/bin/env python3
"""Measures the crowd in Ruster and in Godot on this computer, turn by turn.

    python comparison/compare.py --screen              which Godot settings are the fastest here
    python comparison/compare.py --counts 100 200 400  both engines, several rounds

Both programs have to be built first: see comparison/README.md. Nothing else should be running.
"""

import argparse
import ctypes
import json
import os
import statistics
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if os.name == "nt" else ""
RUSTER = ROOT / "dist" / ("crowd-demo-windows" if os.name == "nt" else "crowd-demo-linux") / f"crowd-demo{EXE}"
GODOT = ROOT / "dist/godot-windows" / f"godot-crowd{EXE}"
SIZE = "1920x1080"
OUT = ROOT / "dist/comparison"

GODOT_SETTINGS = {
    f"{method}, {'8 worker groups' if threads else 'main thread'}, {render} renderer": (method, threads, render)
    for method in ("forward_plus", "mobile")
    for threads in (8, 0)
    for render in ("safe", "separate")
}


def load(seconds):
    """How busy all cores together are, from 0 to 1. Only known on Windows and Linux."""

    def times():
        if os.name == "nt":
            idle, kernel, user = (ctypes.c_ulonglong() for _ in range(3))
            ctypes.windll.kernel32.GetSystemTimes(*(ctypes.byref(t) for t in (idle, kernel, user)))
            return idle.value, kernel.value + user.value
        fields = [int(f) for f in Path("/proc/stat").read_text().split("\n")[0].split()[1:]]
        return fields[3] + fields[4], sum(fields)

    idle, total = times()
    time.sleep(seconds)
    idle2, total2 = times()
    return 1 - (idle2 - idle) / max(total2 - total, 1)


def wait_for_quiet(most, patience=4 * 3600):
    """Other programs at work would be measured too."""
    start = time.time()
    said = False
    while (busy := load(4)) > most:
        if not said:
            print(f"other programs keep the processor {busy:.0%} busy, waiting", flush=True)
            said = True
        if time.time() - start > patience:
            raise SystemExit("the computer did not get quiet")
        time.sleep(6)
    return busy


def run(command, result, quiet):
    before = wait_for_quiet(quiet)
    data = measure(command, result)
    data["load_before"] = round(before, 3)
    data["load_after"] = round(load(3), 3)
    return data


def measure(command, result):
    subprocess.run([str(c) for c in command], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                   timeout=240, cwd=OUT)
    return json.loads(result.read_text())


def ruster(count, seconds, quiet, window):
    result = OUT / "ruster.json"
    return run([RUSTER, "--count", count, "--bench", seconds, "--size", SIZE, *([] if window else ["--no-window"]), "--out", result], result, quiet)


def godot(count, seconds, setting, quiet, window):
    method, threads, render = GODOT_SETTINGS[setting]
    result = OUT / "godot.json"
    return run([GODOT, "--rendering-method", method, "--render-thread", render, "--resolution", SIZE, "--",
                f"count={count}", f"seconds={seconds}", f"threads={threads}", "quit=1", f"present={int(window)}", f"out={result}"], result, quiet)


def show(name, runs):
    if any(r["stalls"] for r in runs):
        print("the window system held frames up: is the screen on?")
    middle = {key: statistics.median(r[key] for r in runs) for key in ("fps", "fps_slowest_hundredth", "ms_p50", "gpu_ms")}
    span = f"{min(r['fps'] for r in runs):.0f} to {max(r['fps'] for r in runs):.0f}"
    print(f"{name:52} {middle['fps']:7.0f} fps ({span}), slowest 1 % {middle['fps_slowest_hundredth']:5.0f}, "
          f"GPU {middle['gpu_ms']:.2f} ms, "
          f"others {max(max(r['load_before'], r['load_after']) for r in runs):.0%}", flush=True)
    return middle


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--screen", action="store_true")
    parser.add_argument("--counts", type=int, nargs="+", default=[100])
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seconds", type=float, default=15)
    parser.add_argument("--godot", default="mobile, 8 worker groups, safe renderer", choices=GODOT_SETTINGS)
    parser.add_argument("--window", action="store_true", help="show the frames; the screen has to be on")
    parser.add_argument("--quiet", type=float, default=0.12, help="most load by other programs, 0 to 1")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    if args.screen:
        for setting in GODOT_SETTINGS:
            show(setting, [godot(args.counts[0], args.seconds, setting, args.quiet, args.window) for _ in range(args.rounds)])
        return
    everything = {}
    for count in args.counts:
        both = {"ruster": [], "godot": []}
        for _ in range(args.rounds):
            both["ruster"].append(ruster(count, args.seconds, args.quiet, args.window))
            both["godot"].append(godot(count, args.seconds, args.godot, args.quiet, args.window))
        a, b = show(f"{count}: Ruster", both["ruster"]), show(f"{count}: Godot, {args.godot}", both["godot"])
        print(f"{count}: {a['fps'] / b['fps']:.1f} times the frame rate", flush=True)
        everything[count] = both
    (OUT / "all.json").write_text(json.dumps(everything, indent=1))


if __name__ == "__main__":
    main()
