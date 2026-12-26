# Ruster and Godot, the same crowd

Two programs draw the same battle: this renderer, and an unchanged Godot 4.8 with its official export templates.

| Ruster | Godot |
|---|---|
| ![Ruster](../docs/ruster.png) | ![Godot](../docs/godot.png) |

## Results

Laptop with an RTX 3070 Ti and 20 threads, Windows 11, 1920 x 1080, Vulkan. Three rounds of 8 seconds, turn by turn; the
middle one counts. The runs without levels of detail are single ones. Godot runs in its fastest setup here: Mobile renderer,
8 worker groups.

| Characters | Ruster | Godot 4.8 | | Ruster without levels of detail | |
|---:|---:|---:|---:|---:|---:|
| 100 | 2202 fps | 659 fps | 3.3 x | 1850 fps | 2.8 x |
| 200 | 1913 fps | 407 fps | 4.7 x | 1225 fps | 3.0 x |
| 400 | 1757 fps | 251 fps | 7.0 x | 730 fps | 2.9 x |

| Characters | Triangles, Ruster | Godot | Ruster without levels of detail | Draws, Ruster | Godot |
|---:|---:|---:|---:|---:|---:|
| 100 | 0.43 M | 0.60 M | 1.22 M | 52 | 222 |
| 200 | 0.65 M | 1.10 M | 2.37 M | 63 | 423 |
| 400 | 0.85 M | 2.06 M | 4.69 M | 65 | 827 |

"Without levels of detail" is the hard case for Ruster: all triangles and a new pose for everybody in every frame, while
Godot keeps its savings.

The frames are drawn whole but not shown in a window; `--window` shows them. In a window Ruster's median frame with 100
characters took 1.05 ms instead of 0.47 ms on this laptop (measured with a slightly older version), because handing it to Windows took longer than drawing it. So in a
window the difference is smaller, most of all with few characters.

### On a phone

Black Shark SKR-A0 from 2018: Snapdragon 845, Adreno 630, Android 10, 2160 x 1080, Vulkan. Frames are not shown, because the
display would hold both to its 60 Hz. Three rounds of 5 seconds, each from a cool start, taking turns at going first; the
middle one counts. Godot runs with the Mobile renderer and 8 worker groups; its Compatibility renderer reached 17 fps.

| Characters | Ruster | Godot 4.8 | | GPU time, Ruster | Godot |
|---:|---:|---:|---:|---:|---:|
| 100 | 114 fps | 41 fps | 2.7 x | 8.7 ms | 23.8 ms |
| 200 | 92 fps | 29 fps | 3.2 x | 10.8 ms | 33.9 ms |
| 400 | 79 fps | 20 fps | 3.9 x | 12.5 ms | 48.7 ms |

Here the GPU is the limit for both. Part of the difference is that Godot draws more triangles, see above.

Within seconds of full load this phone lowers the clock of its GPU from 710 to 520 MHz, for both alike. One run each of 90
seconds with 100 characters:

| | Ruster | Godot 4.8 | |
|---|---:|---:|---:|
| On the screen with V-Sync, average | 60 fps | 21 fps | 2.8 x |
| On the screen with V-Sync, last quarter | 59 fps | 20 fps | 3.0 x |
| Not shown, average | 78 fps | 27 fps | 2.8 x |
| Not shown, last quarter | 70 fps | 26 fps | 2.7 x |

With V-Sync Godot waits for the next step of the display, here every third one. That is why it is slower than its GPU time.

## What is the same

* **The models.** `export_godot` writes the characters out as Ruster has them after loading: one mesh with the weapons in
  it, 22 or 23 bones instead of the 41 of the original, eight clips, and no animation tracks that never change. So Godot
  gets the benefit of that work, too. No vertex has a colour, in neither: that is in the texture.
* **The battle.** Godot plays a recording: where everybody is, which clip starts when, the camera, lamps and glows. Ruster
  runs the battle itself while it is measured.
* **The picture.** 4x MSAA, one sun with a 2048 shadow map in 16 bits, eight lamps computed per vertex (those that reach it), the same fog and
  the same light in the shader. Neither has a post effect.
* **Levels of detail.** Both use fewer triangles for small characters, and both compute a new pose for them only every second
  or third frame, by the same rule. Godot's threshold is set coarse, but it still draws more triangles than Ruster. On
  the laptop that is not what holds it back: its GPU time is a fraction of the frame. On the phone it matters.

## How Godot is set up

* The characters are spread over 8 process groups on the **worker threads**, so the cores share the AnimationPlayers. This
  makes it up to 1.5 times as fast. A group for every character would be slower than no groups at all.
* Nothing but bones is animated, and nothing hangs on the bones: moving nodes from worker threads is expensive.
* All glows are one MultiMesh, filled from the recording in one call.
* The script that moves everybody measures itself (`script_ms`).
* `compare.py --screen` tries Forward+ and Mobile, with and without worker threads, with and without a render thread of its
  own. The comparison uses the fastest.

## What the comparison does not say

* Godot is unchanged here, so it is without the two changes that [led to this renderer](../README.md#why-it-exists).
* Memory traffic and power were not measured here, only time. The numbers for those are from a game.
* This is one kind of scene: many skinned characters, little else. Godot is an engine for whole games and does a lot this
  renderer cannot.
* Godot draws every skinned character on its own. One can get around its skeletons, with animations baked into textures and a
  MultiMesh for example, and be much faster, at the price of blending and of the engine's animation tools. This compares what
  the engines offer.

## Run it

```
python tools/package.py desktop
python comparison/build_godot.py path/to/godot
python comparison/compare.py --screen
python comparison/compare.py --counts 100 200 400
```

And on a phone:

```
python tools/package.py android
python comparison/build_godot.py path/to/godot --android
python comparison/phone.py --install --counts 100 200 400 --rounds 3
python comparison/phone.py --window --seconds 90 --rounds 1
```
