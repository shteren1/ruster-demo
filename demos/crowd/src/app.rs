//! The window (or the phone's screen) around the [`World`].

use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, Result};
use ruster::{Files, Gpu, Settings};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::bench::CROWD;
use crate::world::{Button, World};

#[derive(Debug, Clone)]
pub struct Options {
    pub count: usize,
    /// Run the benchmark for this long, print the result and quit.
    pub bench: Option<f32>,
    pub vsync: bool,
    /// Keep to the display's rate in a benchmark, too.
    pub bench_vsync: bool,
    /// No: whole frames that are shown nowhere, so that no display holds them up.
    pub present: bool,
    pub backends: wgpu::Backends,
    pub settings: Settings,
    pub size: (u32, u32),
    /// Where the result of a benchmark goes.
    pub results: Option<std::path::PathBuf>,
}

/// Seconds of a benchmark started from the screen.
const BENCH_SECONDS: f32 = 60.0;

struct Screen {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

/// A picture that nobody sees, for benchmarks. As in a window, up to two frames are on their way to the GPU while the next
/// one is made.
pub struct Unseen {
    texture: wgpu::Texture,
    under_way: std::collections::VecDeque<wgpu::SubmissionIndex>,
}

impl Unseen {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, (width, height): (u32, u32)) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("unseen"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self { texture, under_way: Default::default() }
    }

    pub fn draw(&mut self, world: &mut World) {
        let size = (self.texture.width(), self.texture.height());
        world.draw(&self.texture.create_view(&Default::default()), size, true);
        let gpu = &world.renderer.gpu;
        self.under_way.extend(gpu.queue.submit([]));
        if self.under_way.len() > 2 {
            let submission_index = self.under_way.pop_front();
            if let Err(e) = gpu.device.poll(wgpu::PollType::Wait { submission_index, timeout: None }) {
                log::warn!("waiting for the GPU: {e}");
            }
        }
    }
}

struct App {
    options: Options,
    files: Box<dyn Files>,
    instance: Option<wgpu::Instance>,
    screen: Option<Screen>,
    world: Option<World>,
    unseen: Option<Unseen>,
    last: Instant,
    mouse: (f32, f32),
    fingers: Vec<(u64, (f32, f32))>,
    /// What the first finger or the mouse button went down on. `None` within: the picture, which turns the camera.
    held: Option<Option<Button>>,
    failure: Option<anyhow::Error>,
}

pub fn run(events: EventLoop<()>, options: Options, files: Box<dyn Files>) -> Result<()> {
    let mut app = App {
        options,
        files,
        instance: None,
        screen: None,
        world: None,
        unseen: None,
        last: Instant::now(),
        mouse: (0.0, 0.0),
        fingers: Vec::new(),
        held: None,
        failure: None,
    };
    events.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

impl App {
    fn open(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let size = winit::dpi::PhysicalSize::new(self.options.size.0, self.options.size.1);
        let window = Arc::new(
            events.create_window(Window::default_attributes().with_title("Ruster crowd").with_inner_size(size))?,
        );
        let backends = self.options.backends;
        let instance = self.instance.get_or_insert_with(|| {
            let mut wants = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(events.owned_display_handle()));
            wants.backends = backends;
            wgpu::Instance::new(wants)
        });
        let surface = instance.create_surface(window.clone())?;
        // After a pause a phone brings a new window; the device and everything on it live on.
        if self.world.is_none() {
            let gpu = pollster::block_on(Gpu::open(instance, Some(&surface)))?;
            let formats = surface.get_capabilities(&gpu.adapter).formats;
            let encodes = |f: &&wgpu::TextureFormat| f.remove_srgb_suffix() != **f;
            let format =
                *formats.iter().find(encodes).or(formats.first()).ok_or_else(|| anyhow!("the GPU cannot draw here"))?;
            self.world = Some(World::new(gpu, format, self.options.settings, &*self.files, self.options.count)?);
            if let Some(seconds) = self.options.bench {
                self.start_bench(seconds, self.options.count);
            }
        }
        let world = self.world.as_ref().expect("made above");
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&world.renderer.gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| anyhow!("the GPU cannot draw here"))?;
        config.format = world.renderer.format();
        config.present_mode = self.present_mode();
        surface.configure(&world.renderer.gpu.device, &config);
        if !self.options.present {
            self.unseen = Some(Unseen::new(&world.renderer.gpu, config.format, (config.width, config.height)));
        }
        window.request_redraw();
        self.screen = Some(Screen { window, surface, config });
        self.last = Instant::now();
        Ok(())
    }

    fn present_mode(&self) -> wgpu::PresentMode {
        let measures = self.world.as_ref().is_some_and(|w| w.bench.is_some());
        if self.options.vsync && (!measures || self.options.bench_vsync) {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        }
    }

    fn configure(&mut self) {
        let mode = self.present_mode();
        if let (Some(screen), Some(world)) = (&mut self.screen, &self.world) {
            screen.config.present_mode = mode;
            screen.surface.configure(&world.renderer.gpu.device, &screen.config);
        }
    }

    fn start_bench(&mut self, seconds: f32, count: usize) {
        if let Some(world) = &mut self.world {
            world.start_bench(seconds, count);
            self.configure();
        }
    }

    fn redraw(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32();
        self.last = now;
        let (Some(screen), Some(world)) = (&self.screen, &mut self.world) else { return };
        let size = (screen.config.width, screen.config.height);
        let ended = world.update(dt);
        if let Some(unseen) = &mut self.unseen {
            unseen.draw(world);
        } else {
            match screen.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(texture) | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                    world.draw(&texture.texture.create_view(&Default::default()), size, true);
                    screen.window.pre_present_notify();
                    world.renderer.gpu.queue.present(texture);
                }
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => self.configure(),
                _ => {}
            }
        }
        if ended {
            self.finish_bench(size);
            if self.options.bench.is_some() {
                events.exit();
                return;
            }
            self.configure();
        }
        if let Some(screen) = &self.screen {
            screen.window.request_redraw();
        }
    }

    fn finish_bench(&self, size: (u32, u32)) {
        let Some(world) = &self.world else { return };
        let Some(report) = &world.report else { return };
        let info = &world.renderer.gpu.info;
        let json = report.json(
            &info.name,
            crate::world::backend_name(info.backend),
            size,
            world.battle.count(),
            world.renderer.settings(),
        );
        println!("{json}");
        log::info!("benchmark: {json}");
        if let Some(path) = &self.options.results {
            if let Err(e) = std::fs::write(path, &json) {
                log::warn!("the result was not written to {}: {e}", path.display());
            }
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        let Some(world) = &mut self.world else { return };
        let on = world.touched(x, y);
        world.report = None;
        self.held = Some(on);
        match on {
            Some(Button::Crowd) => world.slide(x),
            Some(Button::Bench) => self.start_bench(BENCH_SECONDS, CROWD),
            Some(other) => world.switch(other),
            None => {}
        }
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let height = self.screen.as_ref().map_or(720.0, |s| s.config.height as f32);
        let Some(world) = self.world.as_mut().filter(|w| w.bench.is_none()) else { return };
        match self.held {
            Some(Some(Button::Crowd)) => world.slide(to.0),
            Some(None) => {
                world.yaw -= (to.0 - from.0) / height * 3.0;
                world.pitch = (world.pitch + (to.1 - from.1) / height * 2.0).clamp(-0.5, 1.1);
            }
            _ => {}
        }
    }

    fn zoom(&mut self, by: f32) {
        if let Some(world) = self.world.as_mut().filter(|w| w.bench.is_none()) {
            world.zoom = (world.zoom * by).clamp(0.2, 1.6);
        }
    }

    fn finger(&mut self, id: u64, phase: TouchPhase, at: (f32, f32)) {
        let gap = |f: &[(u64, (f32, f32))]| (f[0].1 .0 - f[1].1 .0).hypot(f[0].1 .1 - f[1].1 .1).max(1.0);
        match phase {
            TouchPhase::Started => {
                self.fingers.push((id, at));
                if self.fingers.len() == 1 {
                    self.press(at.0, at.1);
                }
            }
            TouchPhase::Moved => {
                let Some(i) = self.fingers.iter().position(|f| f.0 == id) else { return };
                let before = self.fingers[i].1;
                if self.fingers.len() == 2 {
                    let old = gap(&self.fingers);
                    self.fingers[i].1 = at;
                    self.zoom(old / gap(&self.fingers));
                } else {
                    self.fingers[i].1 = at;
                    self.drag(before, at);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.fingers.retain(|f| f.0 != id);
                if self.fingers.is_empty() {
                    self.held = None;
                }
            }
        }
    }

    fn key(&mut self, key: KeyCode, events: &ActiveEventLoop) {
        if key == KeyCode::Escape {
            events.exit();
        }
        if key == KeyCode::KeyB {
            self.start_bench(BENCH_SECONDS, CROWD);
        }
        let Some(world) = self.world.as_mut().filter(|w| w.bench.is_none()) else { return };
        let count = world.battle.count();
        match key {
            KeyCode::ArrowUp => world.battle.set_count(count + 10),
            KeyCode::ArrowDown => world.battle.set_count(count.saturating_sub(10)),
            KeyCode::KeyS => world.switch(Button::Shadows),
            KeyCode::KeyM => world.switch(Button::Msaa),
            KeyCode::KeyL => world.switch(Button::Lod),
            _ => {}
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.screen.is_none() {
            if let Err(e) = self.open(events) {
                log::error!("{e:#}");
                self.failure = Some(e);
                events.exit();
            }
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.screen = None;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::RedrawRequested => self.redraw(events),
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                if let Some(screen) = &mut self.screen {
                    (screen.config.width, screen.config.height) = (size.width, size.height);
                }
                self.configure();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (from, to) = (self.mouse, (position.x as f32, position.y as f32));
                self.mouse = to;
                self.drag(from, to);
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => self.press(self.mouse.0, self.mouse.1),
                ElementState::Released => self.held = None,
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 60.0,
                };
                self.zoom(0.9f32.powf(lines));
            }
            WindowEvent::Touch(touch) => {
                self.finger(touch.id, touch.phase, (touch.location.x as f32, touch.location.y as f32));
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    self.key(key, events);
                }
            }
            _ => {}
        }
    }
}
