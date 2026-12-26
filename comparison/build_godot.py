#!/usr/bin/env python3
"""Builds the Godot version of the demo into dist/ with an unchanged Godot 4.8 and its export templates.

    python comparison/build_godot.py path/to/godot            for the computer
    python comparison/build_godot.py path/to/godot --android  an APK

For the APK the paths of the Android SDK and the JDK have to be set in Godot's editor settings.
"""

import argparse
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROJECT = ROOT / "comparison/godot"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("godot", type=Path)
    parser.add_argument("--android", action="store_true")
    args = parser.parse_args()
    # Every time, so that both versions always have the same models.
    subprocess.run(["cargo", "run", "--release", "-p", "crowd-demo", "--example", "export_godot", "--",
                    "comparison/godot/data", "100", "200", "400"], check=True, cwd=ROOT)
    env = dict(os.environ)
    preset, to = "Windows", ROOT / "dist/godot-windows/godot-crowd.exe"
    if args.android:
        preset, to = "Android", ROOT / "dist/godot-crowd.apk"
        env.setdefault("GODOT_ANDROID_KEYSTORE_RELEASE_PATH", str(Path.home() / ".android/debug.keystore"))
        env.setdefault("GODOT_ANDROID_KEYSTORE_RELEASE_USER", "androiddebugkey")
        env.setdefault("GODOT_ANDROID_KEYSTORE_RELEASE_PASSWORD", "android")
    to.parent.mkdir(parents=True, exist_ok=True)
    godot = [str(args.godot.resolve()), "--headless", "--path", str(PROJECT)]
    subprocess.run([*godot, "--import"], check=True, stdout=subprocess.DEVNULL)
    subprocess.run([*godot, "--export-release", preset, str(to)], check=True, env=env, stdout=subprocess.DEVNULL)
    print("built", to.relative_to(ROOT), f"{to.stat().st_size / 1e6:.0f} MB")


if __name__ == "__main__":
    main()
