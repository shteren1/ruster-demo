//! The demo without a window: the battle, the camera, what is written on the screen, and drawing all of it.

use std::time::Instant;

use anyhow::{anyhow, Result};
use glam::Vec3;
use ruster::{Camera, Character, Files, Frame, Glow, Gpu, Instance, Lamp, Renderer, Settings, Ui};

use crate::arena::Arena;
use crate::battle::{Battle, MOST, STEP};
use crate::bench::{Bench, Report};
use crate::cast::ARMIES;

const WHITE: [u8; 4] = [240, 244, 255, 255];
const DIM: [u8; 4] = [160, 172, 200, 255];
const PANEL: [u8; 4] = [10, 13, 24, 170];
const ACCENT: [u8; 4] = [255, 176, 60, 255];
/// Torches that always light their surroundings; the other lamps are for the bolts.
pub const TORCH_LAMPS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Button {
    Bench,
    Shadows,
    Msaa,
    Lod,
    Crowd,
}

pub fn backend_name(backend: wgpu::Backend) -> &'static str {
    match backend {
        wgpu::Backend::Gl => "OpenGL",
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Dx12 => "Direct3D 12",
        _ => "other",
    }
}

type Box4 = [f32; 4];

fn inside(b: &Box4, x: f32, y: f32) -> bool {
    x >= b[0] && x <= b[0] + b[2] && y >= b[1] && y <= b[1] + b[3]
}

/// The camera's way around a battle that reaches `reach` metres.
pub fn flight(time: f32, reach: f32, yaw: f32, pitch: f32, zoom: f32) -> Camera {
    let yaw = time * 0.09 + yaw + 0.5;
    let pitch = (0.46 + 0.10 * (time * 0.21).sin() + pitch).clamp(0.08, 1.45);
    let away = (reach * 1.2 + 3.0) * zoom * (1.0 + 0.16 * (time * 0.13).sin());
    let target = Vec3::new(0.0, 0.8, 0.0);
    let way = Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos());
    Camera { eye: target + way * away, target, fov: 0.80 }
}

pub struct World {
    pub renderer: Renderer,
    pub battle: Battle,
    arena: Arena,
    ui: Ui,
    lengths: crate::cast::Lengths,
    ahead: f32,
    time: f32,
    /// Turned by the player, on top of the slow flight.
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    /// Holds the camera where it was at the start.
    pub still: bool,
    pub bench: Option<Bench>,
    pub report: Option<Report>,
    buttons: Vec<(Button, Box4)>,
    recent: Vec<f32>,
    shown: (f32, f32),
    shown_age: f32,
    /// Whether `update` is given real time, so that a frame rate means something.
    pub live: bool,
    characters: Vec<Instance>,
    glows: Vec<Glow>,
    lamps: Vec<Lamp>,
}

impl World {
    pub fn new(
        gpu: Gpu,
        format: wgpu::TextureFormat,
        settings: Settings,
        files: &dyn Files,
        count: usize,
    ) -> Result<World> {
        let start = Instant::now();
        let mut renderer = Renderer::new(gpu, format, settings, MOST as u32)?;
        let loaded: Vec<Result<Character>> = std::thread::scope(|threads| {
            let all: Vec<_> =
                ARMIES.iter().flatten().map(|kind| threads.spawn(|| Character::load(files, &kind.file))).collect();
            all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(anyhow!("a loader thread panicked")))).collect()
        });
        let mut lengths = crate::cast::Lengths::default();
        for (i, character) in loaded.into_iter().enumerate() {
            let character = character?;
            for (slot, clip) in lengths[i / 4][i % 4].iter_mut().zip(&character.rig.clips) {
                *slot = clip.length;
            }
            let levels: Vec<u32> = character.lods.iter().map(|l| (l.end - l.start) / 3).collect();
            log::info!(
                "{}: {} bones, triangles {levels:?}",
                ARMIES[i / 4][i % 4].file.file,
                character.rig.parents.len()
            );
            renderer.add_character(character);
        }
        let arena = Arena::build(files, &mut renderer)?;
        log::info!("loaded in {:.2} s", start.elapsed().as_secs_f32());
        Ok(World {
            renderer,
            battle: Battle::new(lengths, count),
            arena,
            ui: Ui::new(&files.read("font/Lato-Bold.ttf")?)?,
            lengths,
            ahead: 0.0,
            time: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
            still: false,
            bench: None,
            report: None,
            buttons: Vec::new(),
            recent: Vec::new(),
            shown: (0.0, 0.0),
            shown_age: 0.0,
            live: true,
            characters: Vec::new(),
            glows: Vec::new(),
            lamps: Vec::new(),
        })
    }

    pub fn start_bench(&mut self, seconds: f32, count: usize) {
        self.battle = Battle::new(self.lengths, count);
        (self.ahead, self.time, self.yaw, self.pitch, self.zoom) = (0.0, 0.0, 0.0, 0.0, 1.0);
        self.report = None;
        self.bench = Some(Bench::new(seconds));
    }

    /// Moves the battle on by `dt` seconds. True when a benchmark has just ended.
    pub fn update(&mut self, dt: f32) -> bool {
        let mut ended = false;
        let stats = self.renderer.stats();
        if let Some(report) = self.bench.as_mut().and_then(|b| b.add(dt, &stats)) {
            self.bench = None;
            self.report = Some(report);
            ended = true;
        }
        self.recent.push(dt);
        self.shown_age += dt;
        if self.shown_age > 0.5 {
            let count = self.recent.len() as f32;
            let slowest = self.recent.iter().copied().fold(0.0, f32::max);
            self.shown = (count / self.recent.iter().sum::<f32>().max(1e-6), slowest * 1000.0);
            self.recent.clear();
            self.shown_age = 0.0;
        }
        // A long pause (loading, another app in front) is not caught up with.
        let dt = dt.min(0.1);
        self.time += dt;
        self.ahead += dt;
        while self.ahead >= STEP {
            self.ahead -= STEP;
            self.battle.step();
        }
        ended
    }

    fn camera(&self) -> Camera {
        let time = if self.still { 0.0 } else { self.time };
        flight(time, self.battle.radius(), self.yaw, self.pitch, self.zoom)
    }

    pub fn draw(&mut self, target: &wgpu::TextureView, size: (u32, u32), with_ui: bool) {
        let camera = self.camera();
        self.characters.clear();
        self.glows.clear();
        self.lamps.clear();
        self.arena.show(self.time, camera.eye, TORCH_LAMPS, &mut self.glows, &mut self.lamps);
        self.battle.show(self.ahead / STEP, &mut self.characters, &mut self.glows, &mut self.lamps);
        self.ui.clear();
        self.buttons.clear();
        if with_ui {
            self.write(size);
        }
        let frame = Frame {
            camera,
            focus: Vec3::ZERO,
            focus_radius: self.battle.radius() + 3.0,
            characters: &self.characters,
            glows: &self.glows,
            lamps: &self.lamps,
            time: self.time,
        };
        self.renderer.render(&frame, &mut self.ui, target, size);
    }

    fn write(&mut self, size: (u32, u32)) {
        let (width, height) = (size.0 as f32, size.1 as f32);
        let unit = (height.min(width) / 720.0).max(0.6);
        let px = |v: f32| (v * unit).round();
        let (stats, settings) = (self.renderer.stats(), self.renderer.settings());
        let ui = &mut self.ui;

        ui.rect(px(16.0), px(16.0), px(300.0), px(192.0), px(12.0), PANEL);
        if self.live {
            let fps = format!("{:.0}", self.shown.0);
            ui.text(px(32.0), px(24.0), px(52.0), WHITE, &fps);
            let after = ui.text_width(&fps, px(52.0));
            ui.text(px(40.0) + after, px(50.0), px(20.0), DIM, &format!("fps    slowest {:.1} ms", self.shown.1));
        } else {
            ui.text(px(32.0), px(40.0), px(28.0), WHITE, "Still picture");
        }
        let gpu = if stats.gpu_ms > 0.0 { format!("GPU {:.2} ms", stats.gpu_ms) } else { "GPU time unknown".into() };
        let lines = [
            format!("{} characters, {} in view", self.battle.count(), stats.characters),
            format!("{} draws, {:.2} M triangles", stats.draws, stats.triangles as f32 / 1e6),
            format!("CPU {:.2} ms, poses {:.2} ms", stats.cpu_ms, stats.animate_ms),
            gpu,
            format!("{} x {}, {}", size.0, size.1, backend_name(self.renderer.gpu.info.backend)),
        ];
        for (i, line) in lines.iter().enumerate() {
            ui.text(px(32.0), px(86.0 + i as f32 * 23.0), px(17.0), DIM, line);
        }

        if let Some(bench) = &self.bench {
            let (w, x) = (px(420.0), (width - px(420.0)) * 0.5);
            ui.rect(x, px(16.0), w, px(58.0), px(12.0), PANEL);
            ui.text(x + px(18.0), px(24.0), px(18.0), WHITE, &format!("Benchmark, {} characters", self.battle.count()));
            ui.rect(x + px(18.0), px(54.0), w - px(36.0), px(8.0), px(4.0), [60, 68, 92, 255]);
            ui.rect(x + px(18.0), px(54.0), (w - px(36.0)) * bench.progress(), px(8.0), px(4.0), ACCENT);
            return;
        }

        // The crowd slider and the switches.
        let track = [px(32.0), height - px(48.0), (width * 0.42).min(px(460.0)), px(10.0)];
        ui.rect(px(16.0), height - px(98.0), track[2] + px(32.0), px(82.0), px(12.0), PANEL);
        ui.text(px(32.0), height - px(88.0), px(20.0), WHITE, &format!("{} characters", self.battle.count()));
        let part = (self.battle.count() as f32 / MOST as f32).min(1.0);
        ui.rect(track[0], track[1], track[2], track[3], track[3] * 0.5, [60, 68, 92, 255]);
        ui.rect(track[0], track[1], track[2] * part, track[3], track[3] * 0.5, ACCENT);
        let knob = px(26.0);
        ui.rect(
            track[0] + track[2] * part - knob * 0.5,
            track[1] + track[3] * 0.5 - knob * 0.5,
            knob,
            knob,
            knob,
            WHITE,
        );
        self.buttons.push((Button::Crowd, [track[0], height - px(66.0), track[2], px(48.0)]));
        let mut right = width - px(16.0);
        for (button, name, on) in [
            (Button::Bench, "Benchmark", None),
            (Button::Shadows, "Shadows", Some(settings.shadows)),
            (Button::Msaa, "4x MSAA", Some(settings.msaa)),
            (Button::Lod, "LOD", Some(settings.lod)),
        ] {
            let w = ui.text_width(name, px(20.0)) + px(36.0);
            let at = [right - w, height - px(68.0), w, px(52.0)];
            let (back, front) = match on {
                None => (ACCENT, [24, 18, 8, 255]),
                Some(true) => ([52, 84, 150, 230], WHITE),
                Some(false) => (PANEL, DIM),
            };
            ui.rect(at[0], at[1], at[2], at[3], px(12.0), back);
            ui.text(at[0] + px(18.0), at[1] + px(15.0), px(20.0), front, name);
            self.buttons.push((button, at));
            right -= w + px(10.0);
        }

        if let Some(r) = &self.report {
            let (w, h) = (px(460.0), px(232.0));
            let (x, y) = ((width - w) * 0.5, (height - h) * 0.4);
            ui.rect(x, y, w, h, px(16.0), [10, 13, 24, 225]);
            ui.text(x + px(24.0), y + px(18.0), px(44.0), ACCENT, &format!("{:.1} fps", r.fps));
            let lines = [
                format!("{} characters, {:.0} in view on average", self.battle.count(), r.seen),
                format!("slowest 1 %: {:.1} fps", r.low),
                format!("frame: {:.2} ms median, {:.2} ms p99", r.p50, r.p99),
                format!("CPU {:.2} ms, GPU {:.2} ms", r.cpu_ms, r.gpu_ms),
                format!("start to end: {:.0} to {:.0} fps", r.first, r.last),
                format!("{} x {}, {}", size.0, size.1, self.renderer.gpu.info.name),
            ];
            for (i, line) in lines.iter().enumerate() {
                ui.text(x + px(24.0), y + px(78.0 + i as f32 * 24.0), px(18.0), WHITE, line);
            }
        }
    }

    /// What is under a finger or the mouse.
    pub fn touched(&self, x: f32, y: f32) -> Option<Button> {
        self.buttons.iter().find(|(_, b)| inside(b, x, y)).map(|(button, _)| *button)
    }

    /// Sets the crowd from a place along the slider.
    pub fn slide(&mut self, x: f32) {
        if let Some((_, b)) = self.buttons.iter().find(|(button, _)| *button == Button::Crowd) {
            let part = ((x - b[0]) / b[2]).clamp(0.0, 1.0);
            let count = ((part * MOST as f32 / 10.0).round() as usize * 10).max(2);
            if count != self.battle.count() {
                self.battle.set_count(count);
            }
        }
    }

    pub fn switch(&mut self, button: Button) {
        let mut settings = self.renderer.settings();
        match button {
            Button::Shadows => settings.shadows = !settings.shadows,
            Button::Msaa => settings.msaa = !settings.msaa,
            Button::Lod => settings.lod = !settings.lod,
            Button::Bench | Button::Crowd => return,
        }
        self.renderer.set_settings(settings);
    }
}
