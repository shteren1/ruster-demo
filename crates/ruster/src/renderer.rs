use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, bail, Result};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4, Vec4Swizzles};
use rayon::prelude::*;

use crate::anim::{Playback, Rig, PALETTE_TEXELS};
use crate::gpu::Gpu;
use crate::model::{move_vertex, pack, weld, Character, Image, Prop, SkinVertex, StaticVertex};
use crate::ui::{Ui, UiVertex, ATLAS};

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADOW_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth16Unorm;
const SHADOW_SIZE: u32 = 2048;
const MAX_LAMPS: usize = 8;
/// Edge of the squares the scenery is cut into for culling, in metres.
const CHUNK: f32 = 16.0;
/// A level of detail is used down to this height on the screen, in pixels.
const LOD_PIXELS: [f32; 3] = [240.0, 110.0, 50.0];
/// Frames of timing results that may be on their way.
const TIMERS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub shadows: bool,
    /// Four samples per pixel.
    pub msaa: bool,
    /// Characters that are small on the screen: fewer triangles, and a new pose only every second to fourth frame.
    pub lod: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { shadows: true, msaa: true, lod: true }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    /// Vertical, in radians.
    pub fov: f32,
}

/// One character of the crowd. Its index in [`Frame::characters`] should stay the same from frame to frame.
#[derive(Debug, Clone, Copy)]
pub struct Instance {
    pub model: usize,
    pub place: Vec3,
    pub yaw: f32,
    pub size: f32,
    /// 0 to 1: lit up by a hit.
    pub flash: f32,
    pub playback: Playback,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GlowKind {
    Disc,
    /// From the middle to the tip.
    Streak(Vec3),
    /// Flat on the ground.
    Ring,
}

#[derive(Debug, Clone, Copy)]
pub struct Glow {
    pub place: Vec3,
    pub radius: f32,
    pub colour: Vec3,
    pub kind: GlowKind,
}

#[derive(Debug, Clone, Copy)]
pub struct Lamp {
    pub place: Vec3,
    pub reach: f32,
    pub colour: Vec3,
}

/// A piece of scenery and where it stands.
pub struct Placed<'a> {
    pub prop: &'a Prop,
    pub place: Mat4,
    pub casts_shadow: bool,
}

pub struct Frame<'a> {
    pub camera: Camera,
    /// The part of the world that gets shadows.
    pub focus: Vec3,
    pub focus_radius: f32,
    pub characters: &'a [Instance],
    pub glows: &'a [Glow],
    pub lamps: &'a [Lamp],
    /// Seconds.
    pub time: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    /// In view.
    pub characters: u32,
    /// New poses computed this frame.
    pub poses: u32,
    pub draws: u32,
    pub triangles: u32,
    pub animate_ms: f32,
    /// Everything `render` does on the CPU, animation included.
    pub cpu_ms: f32,
    /// Of a frame a little earlier; 0 when the GPU cannot tell.
    pub gpu_ms: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: Mat4,
    light: Mat4,
    eye: Vec4,
    sun: Vec4,
    sun_colour: Vec4,
    sky: Vec4,
    ground: Vec4,
    fog: Vec4,
    right: Vec4,
    up: Vec4,
    screen: Vec4,
    lamp_places: [Vec4; MAX_LAMPS],
    lamp_colours: [Vec4; MAX_LAMPS],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Stand {
    place: [f32; 3],
    /// Of its palette.
    row: f32,
    /// Sine and cosine of the way it faces, times its size.
    turn: [f32; 2],
    size: f32,
    flash: f32,
    /// One bit for each lamp that reaches it.
    lamps: u32,
}

/// The part of a vertex that says where it is. The shadow map needs no more, and neither does a phone's GPU when it sorts
/// the triangles into tiles.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SkinShape {
    position: [f32; 3],
    joints: [u8; 4],
    weights: [u8; 4],
}

/// The part that says what it looks like.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Paint {
    normal: [i8; 4],
    uv: [u16; 2],
}

impl Paint {
    fn new(normal: [i8; 4], uv: [f32; 2]) -> Paint {
        Paint { normal, uv: uv.map(|c| (c.clamp(0.0, 1.0) * 65535.0).round() as u16) }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlowData {
    place: Vec4,
    colour: Vec4,
    along: Vec4,
}

struct Model {
    rig: Rig,
    height: f32,
    reach: f32,
    lods: Vec<Range<u32>>,
    shapes: wgpu::Buffer,
    paints: wgpu::Buffer,
    indices: wgpu::Buffer,
    picture: wgpu::BindGroup,
}

/// A square of the scenery.
pub struct Chunk {
    pub indices: Range<u32>,
    pub middle: Vec3,
    pub radius: f32,
    pub casts_shadow: bool,
}

pub struct Joined {
    pub vertices: Vec<StaticVertex>,
    pub indices: Vec<u32>,
    pub chunks: Vec<Chunk>,
}

struct Scenery {
    places: wgpu::Buffer,
    paints: wgpu::Buffer,
    indices: wgpu::Buffer,
    picture: wgpu::BindGroup,
    chunks: Vec<Chunk>,
}

/// What the last frame knew of the character with this index.
#[derive(Clone, Copy, Default)]
struct Memory {
    model: usize,
    clip: u8,
    drawn: bool,
}

struct Job {
    model: usize,
    playback: Playback,
    due: bool,
}

struct Draw {
    model: usize,
    lod: usize,
    stands: Range<u32>,
}

/// A buffer that is filled anew every frame and grows when it has to.
struct Stream {
    buffer: wgpu::Buffer,
    usage: wgpu::BufferUsages,
}

impl Stream {
    fn new(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> Stream {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        });
        Stream { buffer, usage }
    }

    fn fill<T: Pod>(&mut self, gpu: &Gpu, data: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        if bytes.is_empty() {
            return;
        }
        if bytes.len() as u64 > self.buffer.size() {
            *self = Stream::new(&gpu.device, "stream", (bytes.len() as u64).next_power_of_two(), self.usage);
        }
        gpu.queue.write_buffer(&self.buffer, 0, bytes);
    }
}

struct Timer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    results: Vec<(wgpu::Buffer, Arc<AtomicBool>, bool)>,
    next: usize,
    ms: f32,
}

struct Pipelines {
    character: wgpu::RenderPipeline,
    scenery: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    ui: wgpu::RenderPipeline,
}

struct Layouts {
    globals: wgpu::BindGroupLayout,
    crowd: wgpu::BindGroupLayout,
    picture: wgpu::BindGroupLayout,
    shadow: wgpu::BindGroupLayout,
}

struct Targets {
    size: (u32, u32),
    msaa: bool,
    depth: wgpu::TextureView,
    colour: Option<wgpu::TextureView>,
}

pub struct Renderer {
    pub gpu: Gpu,
    format: wgpu::TextureFormat,
    settings: Settings,
    layouts: Layouts,
    pipelines: Pipelines,
    character_shadow: wgpu::RenderPipeline,
    scenery_shadow: wgpu::RenderPipeline,
    picture_sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    shadow_globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    shadow_globals_group: wgpu::BindGroup,
    crowd_group: wgpu::BindGroup,
    shadow_crowd_group: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    shadow_group: wgpu::BindGroup,
    palette_texture: wgpu::Texture,
    /// In half precision: a millimetre is enough, and the GPU reads them many times over.
    palettes: Vec<[u16; 4]>,
    letters: wgpu::Texture,
    letters_group: wgpu::BindGroup,
    models: Vec<Model>,
    scenery: Option<Scenery>,
    memory: Vec<Memory>,
    stands: Stream,
    /// The lamps that reach each square of the scenery.
    chunk_lamps: Stream,
    glows: Stream,
    ui: Stream,
    targets: Option<Targets>,
    timer: Option<Timer>,
    frame: u32,
    stats: Stats,
}

impl Renderer {
    /// `most` characters at a time can be drawn.
    pub fn new(gpu: Gpu, format: wgpu::TextureFormat, settings: Settings, most: u32) -> Result<Renderer> {
        let device = &gpu.device;
        if most > device.limits().max_texture_dimension_2d {
            bail!("{most} characters are more than the palette texture of this GPU holds");
        }
        let layouts = Layouts::new(device);
        let pipelines = Pipelines::new(device, &layouts, format, settings.msaa);
        let character_shadow =
            shadow_pipeline(device, &layouts.crowd, &character_source(), &[shape_layout(), stand_layout()]);
        let scenery_shadow = shadow_pipeline(device, &layouts.globals, &static_source(), &[place_layout()]);

        let uniform = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<Globals>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let (globals, shadow_globals) = (uniform("globals"), uniform("shadow globals"));
        let globals_of = |buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &layouts.globals,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            })
        };
        let palette_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("palettes"),
            size: wgpu::Extent3d { width: PALETTE_TEXELS as u32, height: most, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let palette_view = palette_texture.create_view(&Default::default());
        let crowd_of = |buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("crowd"),
                layout: &layouts.crowd,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&palette_view) },
                ],
            })
        };

        let shadow_view = attachment(
            device,
            "shadow map",
            (SHADOW_SIZE, SHADOW_SIZE),
            SHADOW_DEPTH,
            1,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_group = picture_group(device, &layouts.shadow, &shadow_view, &shadow_sampler);
        let picture_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("picture"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let letters = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("letters"),
            size: wgpu::Extent3d { width: ATLAS, height: ATLAS, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let letters_group =
            picture_group(device, &layouts.picture, &letters.create_view(&Default::default()), &picture_sampler);

        let vertex = wgpu::BufferUsages::VERTEX;
        Ok(Renderer {
            globals_group: globals_of(&globals),
            shadow_globals_group: globals_of(&shadow_globals),
            crowd_group: crowd_of(&globals),
            shadow_crowd_group: crowd_of(&shadow_globals),
            stands: Stream::new(device, "stands", 64 << 10, vertex),
            chunk_lamps: Stream::new(device, "lamps", 1 << 10, vertex),
            glows: Stream::new(device, "glows", 64 << 10, vertex),
            ui: Stream::new(device, "ui", 64 << 10, vertex),
            timer: gpu.times.then(|| Timer::new(device)),
            palettes: vec![[0; 4]; PALETTE_TEXELS * most as usize],
            memory: vec![Memory::default(); most as usize],
            format,
            settings,
            layouts,
            pipelines,
            character_shadow,
            scenery_shadow,
            picture_sampler,
            globals,
            shadow_globals,
            shadow_view,
            shadow_group,
            palette_texture,
            letters,
            letters_group,
            models: Vec::new(),
            scenery: None,
            targets: None,
            frame: 0,
            stats: Stats::default(),
            gpu,
        })
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        if settings.msaa != self.settings.msaa {
            self.pipelines = Pipelines::new(&self.gpu.device, &self.layouts, self.format, settings.msaa);
        }
        self.settings = settings;
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Returns the number to use in [`Instance::model`].
    pub fn add_character(&mut self, character: Character) -> usize {
        // Buffers are written in steps of four bytes.
        let even = character.indices.len().next_multiple_of(2);
        let indices: Vec<u16> = character.indices.iter().map(|i| *i as u16).chain([0]).take(even).collect();
        let shape = |v: &SkinVertex| SkinShape { position: v.position, joints: v.joints, weights: v.weights };
        let shapes: Vec<SkinShape> = character.vertices.iter().map(shape).collect();
        let paints: Vec<Paint> = character.vertices.iter().map(|v| Paint::new(v.normal, v.uv)).collect();
        self.models.push(Model {
            shapes: filled(&self.gpu, &shapes, wgpu::BufferUsages::VERTEX),
            paints: filled(&self.gpu, &paints, wgpu::BufferUsages::VERTEX),
            indices: filled(&self.gpu, &indices, wgpu::BufferUsages::INDEX),
            picture: self.picture(&character.image),
            lods: character.lods,
            height: character.height,
            reach: character.reach,
            rig: character.rig,
        });
        self.models.len() - 1
    }

    /// Everything that never moves, joined into squares of one draw each. All of it shares the texture of the first.
    pub fn set_scenery(&mut self, placed: &[Placed]) -> Result<()> {
        let Joined { vertices, indices, chunks } = join(placed)?;
        let places: Vec<[f32; 3]> = vertices.iter().map(|v| v.position).collect();
        let paints: Vec<Paint> = vertices.iter().map(|v| Paint::new(v.normal, v.uv)).collect();
        self.scenery = Some(Scenery {
            places: filled(&self.gpu, &places, wgpu::BufferUsages::VERTEX),
            paints: filled(&self.gpu, &paints, wgpu::BufferUsages::VERTEX),
            indices: filled(&self.gpu, &indices, wgpu::BufferUsages::INDEX),
            picture: self.picture(&placed[0].prop.image),
            chunks,
        });
        Ok(())
    }

    fn picture(&self, image: &Image) -> wgpu::BindGroup {
        // Four levels: the textures are patches of plain colour, which further ones would mix.
        let levels = 4.min(image.width.min(image.height).ilog2() + 1);
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let mut level = image.clone();
        for mip in 0..levels {
            if mip > 0 {
                level = halved(&level);
            }
            write_texture(&self.gpu, &texture, mip, (level.width, level.height), 4, &level.rgba);
        }
        picture_group(
            &self.gpu.device,
            &self.layouts.picture,
            &texture.create_view(&Default::default()),
            &self.picture_sampler,
        )
    }

    /// Draws one picture of `size` pixels into `target`, which has the format given to [`Renderer::new`], and submits it.
    pub fn render(&mut self, frame: &Frame, ui: &mut Ui, target: &wgpu::TextureView, size: (u32, u32)) {
        let start = Instant::now();
        self.frame = self.frame.wrapping_add(1);
        let mut stats = Stats::default();

        let aspect = size.0 as f32 / size.1 as f32;
        let camera = &frame.camera;
        let view = Mat4::look_at_rh(camera.eye, camera.target, Vec3::Y);
        let view_proj = Mat4::perspective_rh(camera.fov, aspect, 0.2, 200.0) * view;
        let in_view = Frustum::new(view_proj);
        let sun = Vec3::new(-0.45, 0.8, 0.4).normalize();
        let light = light_matrix(sun, frame.focus, frame.focus_radius);
        let in_light = Frustum::new(light);

        let lamps = &frame.lamps[..frame.lamps.len().min(MAX_LAMPS)];
        let lamps_at = |middle: Vec3, radius: f32| -> u32 {
            let reaches = |l: &Lamp| l.place.distance_squared(middle) < (l.reach + radius) * (l.reach + radius);
            lamps.iter().enumerate().map(|(i, l)| (reaches(l) as u32) << i).sum()
        };

        // Which characters show, and how large.
        let count = frame.characters.len().min(self.memory.len());
        let characters = &frame.characters[..count];
        let pixels_per = size.1 as f32 / (2.0 * (camera.fov * 0.5).tan());
        let buckets = self.models.len() * 4;
        let mut seen: Vec<Vec<Stand>> = vec![Vec::new(); buckets];
        let mut casting: Vec<Vec<Stand>> = vec![Vec::new(); if self.settings.shadows { buckets } else { 0 }];
        let mut jobs = Vec::with_capacity(count);
        for (row, c) in characters.iter().enumerate() {
            let model = &self.models[c.model];
            let radius = model.reach * c.size;
            let middle = c.place + Vec3::Y * (model.height * c.size * 0.5);
            let visible = in_view.sees(middle, radius);
            let casts = self.settings.shadows && in_light.sees(middle, radius);
            let pixels = model.height * c.size * pixels_per / camera.eye.distance(middle).max(0.1);
            let last = model.lods.len() - 1;
            let lod = if self.settings.lod { LOD_PIXELS.iter().filter(|p| pixels < **p).count().min(last) } else { 0 };
            let stand = Stand {
                place: c.place.into(),
                row: row as f32,
                turn: [c.yaw.sin() * c.size, c.yaw.cos() * c.size],
                size: c.size,
                flash: c.flash,
                lamps: if visible { lamps_at(middle, radius) } else { 0 },
            };
            if visible {
                seen[c.model * 4 + lod].push(stand);
                stats.characters += 1;
            }
            if casts {
                let lod = if self.settings.lod { (lod + 1).min(last) } else { 0 };
                casting[c.model * 4 + lod].push(stand);
            }

            let drawn = visible || casts;
            let every = match (self.settings.lod, visible) {
                (false, _) => 1,
                (true, false) => 4,
                (true, true) if pixels > LOD_PIXELS[1] => 1,
                (true, true) if pixels > LOD_PIXELS[2] => 2,
                (true, true) => 3,
            };
            let memory = &mut self.memory[row];
            let changed = memory.model != c.model || memory.clip != c.playback.clip || !memory.drawn;
            let due = drawn && (changed || (self.frame + row as u32).is_multiple_of(every));
            *memory = Memory { model: c.model, clip: c.playback.clip, drawn };
            stats.poses += due as u32;
            jobs.push(Job { model: c.model, playback: c.playback, due });
        }
        for memory in &mut self.memory[count..] {
            memory.drawn = false;
        }

        // Poses, on all cores.
        let animate = Instant::now();
        let models = &self.models;
        self.palettes.par_chunks_mut(PALETTE_TEXELS).zip(jobs.par_iter()).with_min_len(8).for_each(|(palette, job)| {
            if job.due {
                let mut full = [Vec4::ZERO; PALETTE_TEXELS];
                models[job.model].rig.evaluate(&job.playback, &mut full);
                for (half, full) in palette.iter_mut().zip(&full) {
                    *half = full.to_array().map(meshopt::quantize_half);
                }
            }
        });
        stats.animate_ms = animate.elapsed().as_secs_f32() * 1000.0;
        if stats.poses > 0 {
            let rows = bytemuck::cast_slice(&self.palettes[..count * PALETTE_TEXELS]);
            write_texture(&self.gpu, &self.palette_texture, 0, (PALETTE_TEXELS as u32, count as u32), 8, rows);
        }

        // One draw per model and level of detail.
        let mut stands: Vec<Stand> = Vec::new();
        let mut line_up = |buckets: Vec<Vec<Stand>>| -> Vec<Draw> {
            let mut draws = Vec::new();
            for (i, bucket) in buckets.into_iter().enumerate().filter(|(_, b)| !b.is_empty()) {
                let first = stands.len() as u32;
                stands.extend(bucket);
                draws.push(Draw { model: i / 4, lod: i % 4, stands: first..stands.len() as u32 });
            }
            draws
        };
        let (seen, casting) = (line_up(seen), line_up(casting));
        self.stands.fill(&self.gpu, &stands);
        if let Some(scenery) = &self.scenery {
            let reach: Vec<u32> = scenery.chunks.iter().map(|c| lamps_at(c.middle, c.radius)).collect();
            self.chunk_lamps.fill(&self.gpu, &reach);
        }

        let glows: Vec<GlowData> = frame.glows.iter().map(glow_data).collect();
        self.glows.fill(&self.gpu, &glows);
        self.ui.fill(&self.gpu, &ui.vertices);
        if std::mem::take(&mut ui.atlas_changed) {
            write_texture(&self.gpu, &self.letters, 0, (ATLAS, ATLAS), 1, &ui.atlas);
        }

        let mut globals = Globals {
            view_proj,
            light: Mat4::from_translation(Vec3::new(0.5, 0.5, 0.0))
                * Mat4::from_scale(Vec3::new(0.5, -0.5, 1.0))
                * light,
            eye: camera.eye.extend(frame.time),
            sun: sun.extend(if self.settings.shadows { 1.0 / SHADOW_SIZE as f32 } else { 0.0 }),
            sun_colour: Vec4::new(1.25, 1.12, 0.92, 0.0),
            sky: Vec4::new(0.34, 0.42, 0.62, 0.0),
            ground: Vec4::new(0.20, 0.16, 0.17, 0.0),
            fog: Vec4::new(0.035, 0.045, 0.085, 0.006),
            right: view.row(0),
            up: view.row(1),
            screen: Vec4::new(size.0 as f32, size.1 as f32, if is_srgb(self.format) { 0.0 } else { 1.0 }, 0.0),
            lamp_places: [Vec4::ZERO; MAX_LAMPS],
            lamp_colours: [Vec4::ZERO; MAX_LAMPS],
        };
        for (i, lamp) in lamps.iter().enumerate() {
            globals.lamp_places[i] = lamp.place.extend(lamp.reach);
            globals.lamp_colours[i] = lamp.colour.extend(0.0);
        }
        self.gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        let from_sun = Globals { view_proj: light, ..globals };
        self.gpu.queue.write_buffer(&self.shadow_globals, 0, bytemuck::bytes_of(&from_sun));

        self.fit_targets(size);
        let timer = self.timer.as_ref();
        let times = |begin: bool, end: bool| {
            timer.map(|t| wgpu::RenderPassTimestampWrites {
                query_set: &t.queries,
                beginning_of_pass_write_index: begin.then_some(0),
                end_of_pass_write_index: end.then_some(1),
            })
        };
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if self.settings.shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadows"),
                color_attachments: &[],
                depth_stencil_attachment: Some(depth_attachment(&self.shadow_view, wgpu::StoreOp::Store)),
                timestamp_writes: times(true, false),
                ..Default::default()
            });
            self.draw_crowd(&mut pass, &casting, true, &mut stats);
            self.draw_scenery(&mut pass, &in_light, true, &mut stats);
        }
        {
            let targets = self.targets.as_ref().expect("made above");
            let fog = globals.fog.xyz();
            let sky = if is_srgb(self.format) { fog } else { fog.map(encode) };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("picture"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: targets.colour.as_ref().unwrap_or(target),
                    depth_slice: None,
                    resolve_target: targets.colour.as_ref().map(|_| target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: sky.x as f64,
                            g: sky.y as f64,
                            b: sky.z as f64,
                            a: 1.0,
                        }),
                        store: if targets.colour.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                    },
                })],
                depth_stencil_attachment: Some(depth_attachment(&targets.depth, wgpu::StoreOp::Discard)),
                timestamp_writes: times(!self.settings.shadows, true),
                ..Default::default()
            });
            pass.set_bind_group(2, &self.shadow_group, &[]);
            self.draw_crowd(&mut pass, &seen, false, &mut stats);
            self.draw_scenery(&mut pass, &in_view, false, &mut stats);
            pass.set_bind_group(0, &self.globals_group, &[]);
            if !glows.is_empty() {
                pass.set_pipeline(&self.pipelines.glow);
                pass.set_vertex_buffer(0, self.glows.buffer.slice(..));
                pass.draw(0..4, 0..glows.len() as u32);
                stats.draws += 1;
                stats.triangles += glows.len() as u32 * 2;
            }
            if !ui.vertices.is_empty() {
                pass.set_pipeline(&self.pipelines.ui);
                pass.set_bind_group(1, &self.letters_group, &[]);
                pass.set_vertex_buffer(0, self.ui.buffer.slice(..));
                pass.draw(0..ui.vertices.len() as u32, 0..1);
                stats.draws += 1;
                stats.triangles += ui.vertices.len() as u32 / 3;
            }
        }
        if let Some(timer) = &mut self.timer {
            timer.finish(&self.gpu, encoder);
            stats.gpu_ms = timer.ms;
        } else {
            self.gpu.queue.submit([encoder.finish()]);
        }
        stats.cpu_ms = start.elapsed().as_secs_f32() * 1000.0;
        self.stats = stats;
    }

    fn draw_crowd(&self, pass: &mut wgpu::RenderPass, draws: &[Draw], shadow: bool, stats: &mut Stats) {
        if draws.is_empty() {
            return;
        }
        pass.set_pipeline(if shadow { &self.character_shadow } else { &self.pipelines.character });
        pass.set_bind_group(0, if shadow { &self.shadow_crowd_group } else { &self.crowd_group }, &[]);
        let stride = std::mem::size_of::<Stand>() as u64;
        for draw in draws {
            let model = &self.models[draw.model];
            if !shadow {
                pass.set_bind_group(1, &model.picture, &[]);
                pass.set_vertex_buffer(2, model.paints.slice(..));
            }
            pass.set_vertex_buffer(0, model.shapes.slice(..));
            // The offset goes into the buffer and not into the draw: OpenGL ES has no first instance.
            pass.set_vertex_buffer(
                1,
                self.stands.buffer.slice(draw.stands.start as u64 * stride..draw.stands.end as u64 * stride),
            );
            pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint16);
            let lod = model.lods[draw.lod].clone();
            let copies = draw.stands.end - draw.stands.start;
            stats.draws += 1;
            stats.triangles += (lod.end - lod.start) / 3 * copies;
            pass.draw_indexed(lod, 0, 0..copies);
        }
    }

    fn draw_scenery(&self, pass: &mut wgpu::RenderPass, frustum: &Frustum, shadow: bool, stats: &mut Stats) {
        let Some(scenery) = &self.scenery else { return };
        pass.set_pipeline(if shadow { &self.scenery_shadow } else { &self.pipelines.scenery });
        pass.set_bind_group(0, if shadow { &self.shadow_globals_group } else { &self.globals_group }, &[]);
        if !shadow {
            pass.set_bind_group(1, &scenery.picture, &[]);
            pass.set_vertex_buffer(1, scenery.paints.slice(..));
        }
        pass.set_vertex_buffer(0, scenery.places.slice(..));
        pass.set_index_buffer(scenery.indices.slice(..), wgpu::IndexFormat::Uint32);
        for (i, chunk) in scenery.chunks.iter().enumerate() {
            if (!shadow || chunk.casts_shadow) && frustum.sees(chunk.middle, chunk.radius) {
                if !shadow {
                    pass.set_vertex_buffer(2, self.chunk_lamps.buffer.slice(i as u64 * 4..(i as u64 + 1) * 4));
                }
                stats.draws += 1;
                stats.triangles += (chunk.indices.end - chunk.indices.start) / 3;
                pass.draw_indexed(chunk.indices.clone(), 0, 0..1);
            }
        }
    }

    fn fit_targets(&mut self, size: (u32, u32)) {
        let msaa = self.settings.msaa;
        if self.targets.as_ref().is_some_and(|t| t.size == size && t.msaa == msaa) {
            return;
        }
        let device = &self.gpu.device;
        let samples = if msaa { 4 } else { 1 };
        let transient = wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        self.targets = Some(Targets {
            size,
            msaa,
            depth: attachment(device, "depth", size, DEPTH, samples, transient),
            colour: msaa.then(|| attachment(device, "samples", size, self.format, samples, transient)),
        });
    }
}

impl Timer {
    fn new(device: &wgpu::Device) -> Timer {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("times"),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let results = (0..TIMERS)
            .map(|_| {
                (
                    buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
                    Arc::new(AtomicBool::new(false)),
                    false,
                )
            })
            .collect();
        Timer {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("times"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            results,
            next: 0,
            ms: 0.0,
        }
    }

    /// Submits the frame with its times going into a free buffer, and picks up those that have arrived.
    fn finish(&mut self, gpu: &Gpu, mut encoder: wgpu::CommandEncoder) {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        for (buffer, arrived, under_way) in &mut self.results {
            if *under_way && arrived.swap(false, Ordering::Acquire) {
                if let Ok(data) = buffer.get_mapped_range(..) {
                    let ticks: &[u64] = bytemuck::cast_slice(&data);
                    let ms = ticks[1].wrapping_sub(ticks[0]) as f32 * gpu.queue.get_timestamp_period() / 1e6;
                    // Some OpenGL drivers now and then return a stamp that is no time at all.
                    if ms < 1000.0 {
                        self.ms = ms;
                    }
                }
                buffer.unmap();
                *under_way = false;
            }
        }
        let next = self.next;
        let (buffer, arrived, under_way) = &mut self.results[next];
        if *under_way {
            gpu.queue.submit([encoder.finish()]);
            return;
        }
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, buffer, 0, 16);
        gpu.queue.submit([encoder.finish()]);
        let arrived = arrived.clone();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| arrived.store(result.is_ok(), Ordering::Release));
        *under_way = true;
        self.next = (next + 1) % TIMERS;
    }
}

/// Joins scenery that shares one texture into squares of one draw each.
pub fn join(placed: &[Placed]) -> Result<Joined> {
    let first = placed.first().ok_or_else(|| anyhow!("no scenery"))?;
    if placed.iter().any(|p| p.prop.image != first.prop.image) {
        bail!("the scenery has to share one texture");
    }
    let square = |p: &Placed| {
        let at = p.place.w_axis;
        ((at.x / CHUNK).floor() as i32, (at.z / CHUNK).floor() as i32, p.casts_shadow)
    };
    let mut order: Vec<&Placed> = placed.iter().collect();
    order.sort_by_key(|p| square(p));
    let (mut vertices, mut indices, mut chunks) = (Vec::<StaticVertex>::new(), Vec::<u32>::new(), Vec::new());
    for group in order.chunk_by(|a, b| square(a) == square(b)) {
        let (mut corners, mut full) = (Vec::<StaticVertex>::new(), Vec::<u32>::new());
        for p in group {
            let base = corners.len() as u32;
            full.extend(p.prop.indices.iter().map(|i| i + base));
            corners.extend(p.prop.vertices.iter().map(|v| move_vertex(*v, p.place)));
        }
        let (mut corners, full) = weld(&corners, &full);
        let mut all = meshopt::optimize_vertex_cache(&full, corners.len());
        let whole = 0..all.len() as u32;
        pack(&mut corners, &mut all, &[whole]);
        let (first_vertex, first_index) = (vertices.len() as u32, indices.len() as u32);
        let places = || corners.iter().map(|v| Vec3::from(v.position));
        let low = places().fold(Vec3::MAX, Vec3::min);
        let high = places().fold(Vec3::MIN, Vec3::max);
        chunks.push(Chunk {
            indices: first_index..first_index + all.len() as u32,
            middle: (low + high) * 0.5,
            radius: (high - low).length() * 0.5,
            casts_shadow: group[0].casts_shadow,
        });
        indices.extend(all.iter().map(|i| i + first_vertex));
        vertices.extend(corners);
    }
    Ok(Joined { vertices, indices, chunks })
}

struct Frustum([Vec4; 6]);

impl Frustum {
    fn new(m: Mat4) -> Frustum {
        let (x, y, z, w) = (m.row(0), m.row(1), m.row(2), m.row(3));
        Frustum([w + x, w - x, w + y, w - y, z, w - z].map(|p| p / p.xyz().length().max(1e-6)))
    }

    fn sees(&self, middle: Vec3, radius: f32) -> bool {
        self.0.iter().all(|p| p.xyz().dot(middle) + p.w > -radius)
    }
}

/// The sun's view of the part of the world that gets shadows. It moves in whole texels, so edges do not crawl.
fn light_matrix(sun: Vec3, focus: Vec3, radius: f32) -> Mat4 {
    let turn = Mat4::look_at_rh(sun, Vec3::ZERO, Vec3::Y);
    let texel = 2.0 * radius / SHADOW_SIZE as f32;
    let mut middle = turn.transform_point3(focus);
    middle.x = (middle.x / texel).round() * texel;
    middle.y = (middle.y / texel).round() * texel;
    let (near, far) = (-middle.z - radius - 10.0, -middle.z + radius + 10.0);
    Mat4::orthographic_rh(middle.x - radius, middle.x + radius, middle.y - radius, middle.y + radius, near, far) * turn
}

fn is_srgb(format: wgpu::TextureFormat) -> bool {
    format.remove_srgb_suffix() != format
}

fn encode(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn glow_data(glow: &Glow) -> GlowData {
    let (kind, along) = match glow.kind {
        GlowKind::Disc => (0.0, Vec3::ZERO),
        GlowKind::Streak(along) => (1.0, along),
        GlowKind::Ring => (2.0, Vec3::ZERO),
    };
    GlowData { place: glow.place.extend(glow.radius), colour: glow.colour.extend(kind), along: along.extend(0.0) }
}

fn halved(image: &Image) -> Image {
    let (width, height) = ((image.width / 2).max(1), (image.height / 2).max(1));
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..4 {
                let texel = |dx: u32, dy: u32| {
                    let (x, y) = ((x * 2 + dx).min(image.width - 1), (y * 2 + dy).min(image.height - 1));
                    image.rgba[((y * image.width + x) * 4 + channel) as usize] as u32
                };
                rgba.push(((texel(0, 0) + texel(1, 0) + texel(0, 1) + texel(1, 1) + 2) / 4) as u8);
            }
        }
    }
    Image { width, height, rgba }
}

fn filled<T: Pod>(gpu: &Gpu, data: &[T], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mesh"),
        size: bytes.len() as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buffer, 0, bytes);
    buffer
}

fn write_texture(gpu: &Gpu, texture: &wgpu::Texture, mip: u32, size: (u32, u32), texel: u32, data: &[u8]) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: mip,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.0 * texel), rows_per_image: None },
        wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
    );
}

fn attachment(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
    also: wgpu::TextureUsages,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | also,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

fn depth_attachment(view: &wgpu::TextureView, store: wgpu::StoreOp) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store }),
        stencil_ops: None,
    }
}

fn picture_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("picture"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Layouts {
        let globals = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding, visibility, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |ty| wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(ty),
            count: None,
        };
        let make = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let (vertex, fragment) = (wgpu::ShaderStages::VERTEX, wgpu::ShaderStages::FRAGMENT);
        Layouts {
            globals: make("globals", &[globals]),
            crowd: make("crowd", &[globals, texture(1, vertex, wgpu::TextureSampleType::Float { filterable: false })]),
            picture: make(
                "picture",
                &[
                    texture(0, fragment, wgpu::TextureSampleType::Float { filterable: true }),
                    sampler(wgpu::SamplerBindingType::Filtering),
                ],
            ),
            shadow: make(
                "shadow",
                &[texture(0, fragment, wgpu::TextureSampleType::Depth), sampler(wgpu::SamplerBindingType::Comparison)],
            ),
        }
    }
}

const COMMON: &str = include_str!("../shaders/common.wgsl");
const LIT: &str = include_str!("../shaders/lit.wgsl");

fn character_source() -> String {
    format!("{COMMON}{}", include_str!("../shaders/character.wgsl"))
}

fn static_source() -> String {
    format!("{COMMON}{}", include_str!("../shaders/static.wgsl"))
}

const SHAPE_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 4 => Uint8x4, 5 => Unorm8x4];
const PLACE_ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
const PAINT_ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![1 => Snorm8x4, 2 => Unorm16x2];
const STAND_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![6 => Float32x4, 7 => Float32x4, 8 => Uint32];
const LAMPS_ATTRIBUTES: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![8 => Uint32];
const GLOW_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
const UI_ATTRIBUTES: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Float32x4, 4 => Float32];

type VertexLayout = Option<wgpu::VertexBufferLayout<'static>>;

fn layout<T>(step_mode: wgpu::VertexStepMode, attributes: &'static [wgpu::VertexAttribute]) -> VertexLayout {
    Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<T>() as u64, step_mode, attributes })
}

fn shape_layout() -> VertexLayout {
    layout::<SkinShape>(wgpu::VertexStepMode::Vertex, &SHAPE_ATTRIBUTES)
}

fn place_layout() -> VertexLayout {
    layout::<[f32; 3]>(wgpu::VertexStepMode::Vertex, &PLACE_ATTRIBUTES)
}

fn paint_layout() -> VertexLayout {
    layout::<Paint>(wgpu::VertexStepMode::Vertex, &PAINT_ATTRIBUTES)
}

fn lamps_layout() -> VertexLayout {
    layout::<u32>(wgpu::VertexStepMode::Instance, &LAMPS_ATTRIBUTES)
}

fn stand_layout() -> VertexLayout {
    layout::<Stand>(wgpu::VertexStepMode::Instance, &STAND_ATTRIBUTES)
}

struct Look<'a> {
    label: &'a str,
    groups: &'a [Option<&'a wgpu::BindGroupLayout>],
    source: &'a str,
    entry: &'a str,
    buffers: &'a [VertexLayout],
    /// `None` for the shadow map.
    target: Option<(wgpu::TextureFormat, Option<wgpu::BlendState>, u32)>,
    strip: bool,
    cull: bool,
    writes_depth: bool,
    tests_depth: bool,
}

fn pipeline(device: &wgpu::Device, look: Look) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(look.label),
        source: wgpu::ShaderSource::Wgsl(look.source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(look.label),
        bind_group_layouts: look.groups,
        immediate_size: 0,
    });
    let targets = look
        .target
        .map(|(format, blend, _)| [Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })]);
    let compare = if look.tests_depth { wgpu::CompareFunction::Less } else { wgpu::CompareFunction::Always };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(look.label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some(look.entry),
            compilation_options: Default::default(),
            buffers: look.buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: if look.strip {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            cull_mode: look.cull.then_some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: if look.target.is_some() { DEPTH } else { SHADOW_DEPTH },
            depth_write_enabled: Some(look.writes_depth),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: match look.target {
                Some(_) => Default::default(),
                None => wgpu::DepthBiasState { constant: 2, slope_scale: 2.0, clamp: 0.0 },
            },
        }),
        multisample: wgpu::MultisampleState { count: look.target.map_or(1, |t| t.2), ..Default::default() },
        fragment: targets.as_ref().map(|targets| wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn shadow_pipeline(
    device: &wgpu::Device,
    group: &wgpu::BindGroupLayout,
    source: &str,
    buffers: &[VertexLayout],
) -> wgpu::RenderPipeline {
    pipeline(
        device,
        Look {
            label: "shadow",
            groups: &[Some(group)],
            source,
            entry: "vs_shadow",
            buffers,
            target: None,
            strip: false,
            cull: true,
            writes_depth: true,
            tests_depth: true,
        },
    )
}

impl Pipelines {
    fn new(device: &wgpu::Device, layouts: &Layouts, format: wgpu::TextureFormat, msaa: bool) -> Pipelines {
        let samples = if msaa { 4 } else { 1 };
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let solid = |label, group, source: String, buffers: &[VertexLayout]| {
            pipeline(
                device,
                Look {
                    label,
                    groups: &[Some(group), Some(&layouts.picture), Some(&layouts.shadow)],
                    source: &source,
                    entry: "vs",
                    buffers,
                    target: Some((format, None, samples)),
                    strip: false,
                    cull: true,
                    writes_depth: true,
                    tests_depth: true,
                },
            )
        };
        let over =
            |label, groups: &[Option<&wgpu::BindGroupLayout>], source: &str, buffers: &[VertexLayout], blend, depth| {
                pipeline(
                    device,
                    Look {
                        label,
                        groups,
                        source: &format!("{COMMON}{source}"),
                        entry: "vs",
                        buffers,
                        target: Some((format, Some(blend), samples)),
                        strip: depth,
                        cull: false,
                        writes_depth: false,
                        tests_depth: depth,
                    },
                )
            };
        Pipelines {
            character: solid(
                "character",
                &layouts.crowd,
                format!("{}{LIT}{}", character_source(), include_str!("../shaders/character_lit.wgsl")),
                &[shape_layout(), stand_layout(), paint_layout()],
            ),
            scenery: solid(
                "scenery",
                &layouts.globals,
                format!("{}{LIT}{}", static_source(), include_str!("../shaders/static_lit.wgsl")),
                &[place_layout(), paint_layout(), lamps_layout()],
            ),
            glow: over(
                "glow",
                &[Some(&layouts.globals)],
                include_str!("../shaders/glow.wgsl"),
                &[layout::<GlowData>(wgpu::VertexStepMode::Instance, &GLOW_ATTRIBUTES)],
                wgpu::BlendState { color: additive, alpha: additive },
                true,
            ),
            ui: over(
                "ui",
                &[Some(&layouts.globals), Some(&layouts.picture)],
                include_str!("../shaders/ui.wgsl"),
                &[layout::<UiVertex>(wgpu::VertexStepMode::Vertex, &UI_ATTRIBUTES)],
                wgpu::BlendState::ALPHA_BLENDING,
                false,
            ),
        }
    }
}
