#!/usr/bin/env python3
"""Measures both versions of the demo on the Android phone that is connected, turn by turn.

    python comparison/phone.py --install            puts both apps on the phone first
    python comparison/phone.py --screen             tries Godot's setups, to find its fastest
    python comparison/phone.py --counts 50 100 200  compares

A hot phone lowers the clock of its GPU, which would punish whoever runs second. So every run waits until the phone is cool,
the two take turns at going first, and a run during which the clock was lowered is marked "HOT". This can be read on Adreno.

Without --window the frames are drawn whole but shown nowhere, because many phones do not let a program go beyond the rate
of the display. Close other apps, and keep the screen on. The apps stay installed: rs.ruster.crowd and rs.ruster.crowd.godot.
"""

import argparse
import json
import re
import statistics
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUSTER, GODOT = "rs.ruster.crowd", "rs.ruster.crowd.godot"
SETUPS = [
    "threads=8",
    "threads=4",
    "threads=0",
    "threads=8 render_thread=separate",
    "threads=8 renderer=gl_compatibility",
    "threads=0 renderer=gl_compatibility",
]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--serial")
    parser.add_argument("--install", action="store_true")
    parser.add_argument("--screen", action="store_true")
    parser.add_argument("--window", action="store_true", help="show the frames")
    parser.add_argument("--vsync", choices=["1", "mailbox"], default="1", help="with --window: keep to the display's rate or not")
    parser.add_argument("--counts", type=int, nargs="+", default=[100], help="100, 200 or 400")
    parser.add_argument("--seconds", type=int, default=5)
    parser.add_argument("--rounds", type=int, default=2)
    parser.add_argument("--cool", type=float, default=37.0, help="GPU temperature to wait for before a run, in Celsius")
    parser.add_argument("--godot", default=SETUPS[0], help="Godot's setup, as --screen names it")
    parser.add_argument("--ruster", default="", help="for example lod=0 or backend=gl")
    args = parser.parse_args()
    adb = ["adb", *(["-s", args.serial] if args.serial else [])]

    def call(*command, check=True):
        done = subprocess.run([*adb, *command], capture_output=True, text=True, encoding="utf-8", errors="replace")
        if check and done.returncode:
            raise SystemExit(f"adb {' '.join(command)}: {done.stderr or done.stdout}")
        return done.stdout

    def gpu(*names):
        files = " ".join(f"/sys/class/kgsl/kgsl-3d0/{name}" for name in names)
        return [int(v) for v in call("shell", f"cat {files} 2>/dev/null", check=False).replace("%", "").split()]

    def heat():
        """By how many steps the phone holds the GPU's clock back, and the GPU's temperature. Nothing if it does not say."""
        values = gpu("thermal_pwrlevel", "temp")
        return (values[0], values[1] / 1000) if len(values) == 2 else (0, 0.0)

    def cool_down():
        end = time.time() + 180
        while time.time() < end:
            held_back, celsius = heat()
            if held_back == 0 and celsius <= args.cool:
                return
            time.sleep(1)
        print("the phone does not cool down")

    def measure(package, count, setup):
        asked = f"count={count} seconds={args.seconds} {f'vsync={args.vsync}' if args.window else 'present=0'} {setup}".strip()
        if len(asked) > 91:
            raise SystemExit(f"too long for a property: {asked}")
        call("shell", "am", "force-stop", package)
        cool_down()
        # A key that does nothing by itself keeps the screen from turning off in the middle of a run.
        call("shell", "input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; input keyevent KEYCODE_SHIFT_LEFT")
        call("shell", f"setprop debug.crowd '{asked}'")
        call("shell", "monkey", "-p", package, "-c", "android.intent.category.LAUNCHER", "1")
        log, samples = "", []
        end = time.time() + args.seconds + 40
        while time.time() < end:
            time.sleep(1)
            sample = gpu("thermal_pwrlevel", "temp", "gpuclk", "gpu_busy_percentage")
            if len(sample) == 4:
                samples.append(sample)
            # Godot starts itself again for some setups, with a new process.
            pid = call("shell", "pidof", package, check=False).split()
            if pid:
                log = call("logcat", "-d", "-v", "raw", f"--pid={pid[0]}")
            # Either engine prints one flat JSON object over several lines.
            if found := re.findall(r"\{[^{}]*\"fps\"[^{}]*\}", log):
                call("shell", "am", "force-stop", package)
                result = json.loads(found[-1])
                if result["characters"] != count:
                    raise SystemExit(f"{package} drew {result['characters']} characters instead of {count}")
                result["gpu_held_back"] = max((s[0] for s in samples), default=0)
                # The later half, when it no longer loads or warms up.
                steady = samples[len(samples) // 2:-1]
                if steady:
                    result["gpu_mhz"] = statistics.mean(s[2] for s in steady) / 1e6
                    result["gpu_busy"] = statistics.mean(s[3] for s in steady)
                    result["gpu_celsius_end"] = steady[-1][1] / 1000
                result["samples"] = samples
                return result
        call("shell", "am", "force-stop", package)
        print(log[-2000:])
        raise SystemExit(f"{package} gave no result for {asked}")

    def show(name, r):
        print(f"{name:52} {r['fps']:6.1f} fps, slowest 1 % {r['fps_slowest_hundredth']:5.1f}, GPU {r['gpu_ms']:5.1f} ms, start to "
              f"end {r['fps_first_quarter']:.0f} to {r['fps_last_quarter']:.0f}, {r['width']}x{r['height']}, {r['backend']}, "
              f"{r.get('gpu_mhz', 0):.0f} MHz, {r.get('gpu_busy', 0):.0f} % busy, {r.get('gpu_celsius_end', 0):.0f} C, "
              f"{'HOT' if r['gpu_held_back'] else 'cool'}", flush=True)

    if args.install:
        for apk in ("crowd-demo.apk", "godot-crowd.apk"):
            call("install", "-r", str(ROOT / "dist" / apk))
    everything = {}
    try:
        for count in args.counts:
            if args.screen:
                for setup in SETUPS:
                    show(f"{count}: Godot, {setup}", measure(GODOT, count, setup))
                continue
            runs = everything[count] = {"ruster": [], "godot": []}
            both = [("ruster", RUSTER, args.ruster), ("godot", GODOT, args.godot)]
            for turn in range(args.rounds):
                for name, package, setup in both if turn % 2 == 0 else reversed(both):
                    runs[name].append(measure(package, count, setup))
                    show(f"{count}: {name} {setup}", runs[name][-1])
            ruster, godot = (statistics.median(r["fps"] for r in runs[name]) for name in ("ruster", "godot"))
            print(f"{count}: Ruster {ruster:.0f} fps, Godot {godot:.0f} fps, {ruster / godot:.1f} times the frame rate", flush=True)
    finally:
        call("shell", "setprop debug.crowd ''", check=False)
        if everything:
            kind = f"window_{args.vsync}" if args.window else "unseen"
            name = f"phone_{kind}_{args.seconds}s.json"
            (ROOT / "dist" / name).write_text(json.dumps(everything, indent=1))


if __name__ == "__main__":
    main()
