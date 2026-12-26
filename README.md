# Ruster

A small renderer in Rust for one hard thing: **a hundred and more animated characters fighting on the screen of a phone.**

![400 characters](docs/crowd.png)

It runs on [wgpu](https://wgpu.rs): Vulkan, Metal, Direct3D 12, and OpenGL ES 3.0 for old phones, all from the same code and
the same shaders. There is no compute shader and no storage buffer in it, because OpenGL ES 3.0 has neither.

## Try it

There are builds for Windows and Android under [Releases](../../releases). Or, with Rust installed:

```
cargo run --release -p crowd-demo
```

Drag to turn, scroll or pinch to zoom, and move the slider from 2 to 400 characters. `--help` lists the options.

For an Android phone, `python tools/package.py android` builds `dist/crowd-demo.apk` (needs the Android SDK with an NDK).

## Measure it

```
cargo run --release -p crowd-demo -- --bench 60
```

The benchmark is the button in the corner, too. It is 100 characters and always the same battle and camera flight. The result
is JSON: average and slowest 1 % frame rate, frame time percentiles, CPU and GPU time, and the frame rate of the first and
of the last quarter, which drift apart on a phone that gets hot. On a phone it is written to the app's files folder.

A benchmark runs without vsync where the system allows it. Many phones do not, and then the display's rate is the ceiling.

On a laptop (RTX 3070 Ti, 20 threads, 1920 x 1080, 4x MSAA, Vulkan), against the fastest of eight setups of an unchanged
Godot 4.8 that draws the same battle with the same models:

| Characters | Ruster | Godot 4.8 | |
|---:|---:|---:|---:|
| 100 | 2202 fps | 659 fps | 3.3 x |
| 200 | 1913 fps | 407 fps | 4.7 x |
| 400 | 1757 fps | 251 fps | 7.0 x |

And on a phone from 2018 (Snapdragon 845, Adreno 630, Android 10, 2160 x 1080, 4x MSAA, Vulkan), still cool:

| Characters | Ruster | Godot 4.8 | |
|---:|---:|---:|---:|
| 100 | 114 fps | 41 fps | 2.7 x |
| 200 | 92 fps | 29 fps | 3.2 x |
| 400 | 79 fps | 20 fps | 3.9 x |

After a minute and a half the phone is hot and slows both down: with 100 characters on the screen, 59 fps against 20.

These are whole frames that are not shown in a window, but for the last sentence. What is the same, what is not, and how to repeat it is in
[comparison](comparison/README.md).

## How it works

* **One draw per model and level of detail.** All knights of one level of detail are one instanced draw. A battle of 400 is
  about 70 draws, shadows and scenery included.
* **The bones are a texture.** Every character has a row of 96 texels, three for each of up to 32 bones, and the vertex
  shader reads it with `textureLoad`.
* **Poses on all cores.** Characters that are small on the screen get a new pose every second to fourth frame, spread out so
  that every frame has the same work. Bones that move no vertex are dropped when a model is loaded.
* **Levels of detail are index ranges** over one vertex buffer, made with [meshopt](https://github.com/gwihlidal/meshopt-rs)
  when a model is loaded.
* **Little per vertex.** A phone's GPU writes what the vertex shader returns to memory, so that is three `vec4` and no more: a
  part without a texture gets a patch of its colour in the texture instead of a colour in every vertex. Positions and bones lie
  apart from the rest, for the shadow map and for sorting triangles into tiles.
* **Two render passes.** One for the shadow map and one for everything else. Depth and the samples of MSAA are never written
  to memory, which phone GPUs reward.

## What is where

| | |
|---|---|
| `crates/ruster` | the renderer: glTF models, poses, crowd, shadows, glows, text |
| `demos/crowd` | the battle, the arena, the benchmark, the window |
| `comparison` | the same battle in Godot, and the scripts that measure both |
| `tools/package.py` | builds a folder or an APK to give away |
| `assets` | models and font, see [ASSETS.md](ASSETS.md) |

`cargo test` checks that the battle plays the same every time and that all models load whole. For working on the code,
`cargo run --profile quick -p crowd-demo` builds faster.

## What it is not

It is not a game engine: no editor, no physics, no sound, no scene files. It draws opaque characters with one texture each,
one sun with a shadow, and up to eight lamps.

## Licence

The code is under the [MIT licence](LICENSE-MIT) or the [Apache licence 2.0](LICENSE-APACHE), whichever you prefer. The models
and the font have their own, see [ASSETS.md](ASSETS.md).
