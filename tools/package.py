#!/usr/bin/env python3
"""Builds the crowd demo for giving away, into dist/.

    python tools/package.py desktop          a folder for the system this runs on
    python tools/package.py android          an APK for 64-bit phones
    python tools/package.py android --arm32  an APK for 64-bit and 32-bit phones

Android needs ANDROID_HOME with an NDK, build-tools and a platform in it, a JDK, and
`rustup target add aarch64-linux-android` (and `armv7-linux-androideabi` for --arm32).
"""

import argparse
import os
import platform
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
WINDOWS = os.name == "nt"
MIN_SDK = 24
ABIS = {
    "arm64-v8a": ("aarch64-linux-android", "aarch64-linux-android"),
    "armeabi-v7a": ("armv7-linux-androideabi", "armv7a-linux-androideabi"),
}


def run(*command, env=None):
    print("+", *(str(c) for c in command[:4]), "..." if len(command) > 4 else "", flush=True)
    subprocess.run([str(c) for c in command], check=True, cwd=ROOT, env=env)


def clean_env():
    """Without this the programs contain the folders of the computer they were built on."""
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    # Of those that match, the last one counts.
    folders = [(Path.home(), "home"), (home, "cargo"), (Path(sysroot), "rust"), (ROOT, "ruster")]
    env = dict(os.environ)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(f"--remap-path-prefix={path}={name}" for path, name in folders)
    return env


def newest(folder):
    def version(path):
        return [int(part) for part in path.name.replace("android-", "").replace("-", ".").split(".") if part.isdigit()]

    found = sorted((p for p in folder.iterdir() if p.is_dir()), key=version)
    if not found:
        sys.exit(f"nothing is installed in {folder}")
    return found[-1]


def desktop():
    run("cargo", "build", "--release", "-p", "crowd-demo", env=clean_env())
    name = "crowd-demo.exe" if WINDOWS else "crowd-demo"
    to = DIST / f"crowd-demo-{platform.system().lower()}"
    to.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / "target/release" / name, to / name)
    shutil.copytree(ROOT / "assets", to / "assets", dirs_exist_ok=True)
    print("built", to.relative_to(ROOT))


def android(arm32):
    if "ANDROID_HOME" not in os.environ:
        sys.exit("set ANDROID_HOME")
    sdk = Path(os.environ["ANDROID_HOME"])
    ndk = Path(os.environ.get("ANDROID_NDK_HOME") or newest(sdk / "ndk"))
    tools, android_platform = newest(sdk / "build-tools"), newest(sdk / "platforms")
    api = android_platform.name.split("-")[1].split(".")[0]
    llvm = next((ndk / "toolchains/llvm/prebuilt").iterdir()) / "bin"
    script, program = (".cmd", ".exe") if WINDOWS else ("", "")

    env = clean_env()
    libraries = []
    for abi in ["arm64-v8a"] + (["armeabi-v7a"] if arm32 else []):
        target, clang = ABIS[abi]
        under = target.replace("-", "_")
        compiler = llvm / f"{clang}{MIN_SDK}-clang"
        env[f"CARGO_TARGET_{under.upper()}_LINKER"] = f"{compiler}{script}"
        env[f"CC_{under}"] = f"{compiler}{script}"
        env[f"CXX_{under}"] = f"{compiler}++{script}"
        env[f"AR_{under}"] = str(llvm / f"llvm-ar{program}")
        # The C++ library goes into ours, so the package holds one library.
        env[f"CXXSTDLIB_{under}"] = "c++_static"
        run("cargo", "build", "--release", "-p", "crowd-demo", "--lib", "--target", target, env=env)
        libraries.append((abi, ROOT / "target" / target / "release/libcrowd.so"))

    DIST.mkdir(exist_ok=True)
    # Steps on the way to the package stay with the other build output.
    bare, aligned, apk = ROOT / "target/bare.apk", ROOT / "target/aligned.apk", DIST / "crowd-demo.apk"
    run(tools / f"aapt2{program}", "link", "-o", bare, "--manifest", ROOT / "demos/crowd/android/AndroidManifest.xml",
        "-I", android_platform / "android.jar", "--min-sdk-version", MIN_SDK, "--target-sdk-version", api,
        "--version-code", 1, "--version-name", "0.1.0")
    with zipfile.ZipFile(bare, "a") as package:
        for abi, library in libraries:
            package.write(library, f"lib/{abi}/libcrowd.so", zipfile.ZIP_STORED)
        for file in sorted((ROOT / "assets").rglob("*")):
            if file.is_file():
                package.write(file, f"assets/{file.relative_to(ROOT / 'assets').as_posix()}", zipfile.ZIP_DEFLATED)
    run(tools / f"zipalign{program}", "-f", "-P", 16, 4, bare, aligned)

    # The debug key every Android developer has: enough to install, not to publish in a store.
    key = Path.home() / ".android/debug.keystore"
    if not key.exists():
        key.parent.mkdir(exist_ok=True)
        keytool = Path(os.environ["JAVA_HOME"]) / "bin/keytool" if "JAVA_HOME" in os.environ else "keytool"
        run(keytool, "-genkeypair", "-keystore", key, "-storepass", "android", "-keypass", "android",
            "-alias", "androiddebugkey", "-keyalg", "RSA", "-validity", 10000, "-dname", "CN=Android Debug,O=Android,C=US")
    signer = tools / ("apksigner.bat" if WINDOWS else "apksigner")
    run(signer, "sign", "--ks", key, "--ks-pass", "pass:android", "--v4-signing-enabled", "false", "--out", apk, aligned)
    run(signer, "verify", apk)
    print("built", apk.relative_to(ROOT), f"{apk.stat().st_size / 1e6:.1f} MB")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("what", choices=["desktop", "android"])
    parser.add_argument("--arm32", action="store_true", help="also for 32-bit phones")
    args = parser.parse_args()
    if args.what == "desktop":
        desktop()
    else:
        android(args.arm32)


if __name__ == "__main__":
    main()
