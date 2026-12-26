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

## Why it exists

It started with a game of ours that ran on Godot and took too much power on phones. A large part of the reason was not what it
drew, but how often the picture went through memory.

The GPU of a phone draws a picture in small tiles, in fast memory on the chip. At the end of a render pass the tiles are written
to the main memory, and if another pass goes on with the picture, they are read back. That is the whole screen each time, and it
costs a lot of power, though the GPU's timer hardly shows it. So a phone wants few passes, and nothing stored that nobody reads.

This is what it did for that game on a OnePlus 12 (Adreno 750), at full resolution in the same place:

| Godot client of the game | Written to memory per frame | Power of the whole phone |
|---|---:|---:|
| All effects on, which split the frame into several passes | 43.7 MB | 4.0 W |
| The world in one pass, unchanged engine | 13.2 MB | 3.0 W |
| With our two changes to the engine | 9.8 MB | 2.7 W |

Most of it came from leaving out effects that split the frame. Other things were improved on the way too, so not every watt is due
to the passes.

We offered both changes to Godot on 16 December 2026. [One](https://github.com/godotengine/godot/pull/126558), based on patches
by Lukas Anda, draws the tone mapping and the interface in one pass and does not store what nobody reads. The
[other](https://github.com/godotengine/godot/pull/126557) keeps the shadows of things that do not move. Both were closed the same
day: they were written with AI, which Godot does not accept, and it does not take large changes from new contributors. Those are the
project's rules, and the technique was not discussed. But it meant keeping an engine of our own either way, so why not one made
for exactly this.

**Lukas Anda wrote the first version of that engine, Ruster**, and we have refined it since. This repository is a small renderer
written anew on the same ideas, not the engine of the game.

## How it works

* **Two render passes.** One for the shadow map and one for everything else, the writing on the screen included. The picture is
  stored once. Depth and the samples of MSAA never leave the tiles, see [above](#why-it-exists).
* **One draw per model and level of detail.** All knights of one level of detail are one instanced draw. A battle of 400 is
  about 70 draws, shadows and scenery included, where Godot needs 827. That saves the work of the CPU for every draw.
* **The bones are a texture.** Every character has a row of 96 texels, three for each of up to 32 bones, and the vertex
  shader reads it with `textureLoad`.
* **Cheap poses, on all cores.** Characters that are small on the screen get a new pose every second to fourth frame, spread out
  so that every frame has the same work. Bones that move no vertex are dropped when a model is loaded. What is left is shared
  among the cores with [rayon](https://github.com/rayon-rs/rayon), eight characters or more at a time. On the laptop that takes
  the CPU time from 0.86 to 0.54 ms with 400 characters that all get a new pose in every frame. With 100 it makes no difference
  there: the poses are cheap enough for one core.
* **Levels of detail are index ranges** over one vertex buffer, made with [meshopt](https://github.com/gwihlidal/meshopt-rs)
  when a model is loaded.
* **Little per vertex.** A phone's GPU writes what the vertex shader returns to memory, so that is three `vec4` and no more: a
  part without a texture gets a patch of its colour in the texture instead of a colour in every vertex. Positions and bones lie
  apart from the rest, for the shadow map and for sorting triangles into tiles.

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
