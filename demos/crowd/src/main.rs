use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use crowd::app::{self, Options};
use crowd::battle::STEP;
use crowd::world::World;
use ruster::{Files, Gpu, Settings};

const HELP: &str = "\
crowd-demo [options]

  --count N           characters to start with (2 to 400)
  --bench [SECONDS]   run the benchmark, print the result as JSON and quit
  --out FILE          also write the result of a benchmark to FILE
  --backend NAME      vulkan, gl, dx12 or metal
  --size WxH          size of the window or picture
  --no-vsync --no-shadows --no-msaa --no-lod

Without a window:
  --no-window         with --bench: whole frames that are shown nowhere
  --picture FILE      write a picture (PNG)
  --at SECONDS        the moment of the picture
  --no-ui             leave the writing out of the picture
  --film N            write N pictures, a sixtieth of a second apart, numbered after the name in --picture
  --zoom PART         nearer than 1, farther than 1
  --still             the camera does not move
  --frames N          draw N frames after that and print what they took

Keys: up/down characters, S shadows, M MSAA, L level of detail, B benchmark, Esc quit.";

struct Folder(PathBuf);

impl Files for Folder {
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        let path = self.0.join(path);
        std::fs::read(&path).with_context(|| path.display().to_string())
    }
}

/// The `assets` folder beside the program or above it, or above the current folder.
fn assets() -> Result<Folder> {
    let program = std::env::current_exe()?;
    let here = std::env::current_dir()?;
    program
        .ancestors()
        .skip(1)
        .chain(here.ancestors())
        .map(|folder| folder.join("assets"))
        .find(|assets| assets.join("font").is_dir())
        .map(Folder)
        .ok_or_else(|| anyhow!("there is no assets folder beside the program"))
}

struct Offscreen {
    picture: Option<PathBuf>,
    at: f32,
    film: u32,
    zoom: f32,
    still: bool,
    frames: u32,
    ui: bool,
    bench: bool,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_hal=error,wgpu_core=warn,naga=warn"),
    )
    .init();
    let mut options = Options {
        count: crowd::bench::CROWD,
        bench: None,
        vsync: true,
        bench_vsync: false,
        present: true,
        backends: wgpu::Backends::VULKAN | wgpu::Backends::METAL | wgpu::Backends::GL,
        settings: Settings::default(),
        size: (1600, 900),
        results: None,
    };
    let mut offscreen =
        Offscreen { picture: None, at: 0.0, film: 0, zoom: 1.0, still: false, frames: 0, ui: true, bench: false };
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            options.bench = Some(match args.peek().and_then(|a| a.parse().ok()) {
                Some(seconds) => {
                    args.next();
                    seconds
                }
                None => 60.0,
            });
            continue;
        }
        let mut value = || args.next().ok_or_else(|| anyhow!("{arg} needs a value"));
        match arg.as_str() {
            "--count" => options.count = value()?.parse()?,
            "--out" => options.results = Some(value()?.into()),
            "--size" => {
                let size = value()?;
                let (w, h) = size.split_once('x').ok_or_else(|| anyhow!("--size wants WxH"))?;
                options.size = (w.parse()?, h.parse()?);
            }
            "--backend" => {
                options.backends = match value()?.as_str() {
                    "vulkan" => wgpu::Backends::VULKAN,
                    "gl" => wgpu::Backends::GL,
                    "dx12" => wgpu::Backends::DX12,
                    "metal" => wgpu::Backends::METAL,
                    other => bail!("no backend named {other}"),
                }
            }
            "--no-vsync" => options.vsync = false,
            "--no-shadows" => options.settings.shadows = false,
            "--no-msaa" => options.settings.msaa = false,
            "--no-lod" => options.settings.lod = false,
            "--picture" => offscreen.picture = Some(value()?.into()),
            "--at" => offscreen.at = value()?.parse()?,
            "--frames" => offscreen.frames = value()?.parse()?,
            "--film" => offscreen.film = value()?.parse()?,
            "--zoom" => offscreen.zoom = value()?.parse()?,
            "--still" => offscreen.still = true,
            "--no-window" => offscreen.bench = true,
            "--no-ui" => offscreen.ui = false,
            _ => {
                println!("{HELP}");
                return Ok(());
            }
        }
    }
    let files = assets()?;
    if offscreen.picture.is_some() || offscreen.frames > 0 || offscreen.bench {
        return draw_offscreen(&options, &offscreen, &files);
    }
    app::run(winit::event_loop::EventLoop::new()?, options, Box::new(files))
}

fn draw_offscreen(options: &Options, what: &Offscreen, files: &dyn Files) -> Result<()> {
    let mut wants = wgpu::InstanceDescriptor::new_without_display_handle();
    wants.backends = options.backends;
    let instance = wgpu::Instance::new(wants);
    let gpu = pollster::block_on(Gpu::open(&instance, None))?;
    println!("{} ({:?})", gpu.info.name, gpu.info.backend);
    let (width, height) = options.size;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    let mut world = World::new(gpu, format, options.settings, files, options.count)?;
    world.live = false;
    world.zoom = what.zoom;
    world.still = what.still;
    let wait = |world: &World| {
        let _ = world.renderer.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    };
    if let (true, Some(seconds)) = (what.bench, options.bench) {
        return bench_offscreen(&mut world, options, seconds);
    }
    for _ in 0..(what.at / STEP) as u32 {
        world.update(STEP);
    }
    // More than once, so the numbers on the picture are those of a frame.
    for _ in 0..3 {
        world.draw(&view, options.size, what.ui);
        wait(&world);
    }
    if let Some(path) = &what.picture {
        save(&world, &texture, path)?;
        println!("wrote {}", path.display());
        for number in 0..what.film {
            world.update(1.0 / 60.0);
            world.draw(&view, options.size, what.ui);
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            save(&world, &texture, &path.with_file_name(format!("{name}_{number:04}.png")))?;
        }
    }
    if what.frames > 0 {
        let (mut cpu, mut poses, mut gpu_ms, mut draws, mut triangles, mut seen) = (0.0, 0.0, 0.0, 0, 0u64, 0);
        for _ in 0..what.frames {
            world.update(1.0 / 60.0);
            world.draw(&view, options.size, what.ui);
            wait(&world);
            let s = world.renderer.stats();
            cpu += s.cpu_ms;
            poses += s.animate_ms;
            gpu_ms += s.gpu_ms;
            draws += s.draws;
            triangles += s.triangles as u64;
            seen += s.characters;
        }
        let n = what.frames as f32;
        println!(
            "{} characters, {:.0} in view: CPU {:.2} ms (poses {:.2}), GPU {:.2} ms, {:.0} draws, {:.2} M triangles",
            world.battle.count(),
            seen as f32 / n,
            cpu / n,
            poses / n,
            gpu_ms / n,
            draws as f32 / n,
            triangles as f64 / n as f64 / 1e6,
        );
    }
    Ok(())
}

fn bench_offscreen(world: &mut World, options: &Options, seconds: f32) -> Result<()> {
    world.live = true;
    world.start_bench(seconds, options.count);
    let mut unseen = app::Unseen::new(&world.renderer.gpu, world.renderer.format(), options.size);
    let mut last = std::time::Instant::now();
    loop {
        let now = std::time::Instant::now();
        let ended = world.update((now - last).as_secs_f32());
        last = now;
        if ended {
            break;
        }
        unseen.draw(world);
    }
    let info = &world.renderer.gpu.info;
    let (backend, settings) = (crowd::world::backend_name(info.backend), world.renderer.settings());
    if let Some(report) = &world.report {
        let json = report.json(&info.name, backend, options.size, world.battle.count(), settings);
        println!("{json}");
        if let Some(path) = &options.results {
            std::fs::write(path, json)?;
        }
    }
    Ok(())
}

fn save(world: &World, texture: &wgpu::Texture, path: &std::path::Path) -> Result<()> {
    let gpu = &world.renderer.gpu;
    let (width, height) = (texture.width(), texture.height());
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("picture"),
        size: (row * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |_| {});
    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = buffer.get_mapped_range(..)?;
    let pixels: Vec<u8> = data.chunks(row as usize).flat_map(|r| &r[..width as usize * 4]).copied().collect();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(())
}
