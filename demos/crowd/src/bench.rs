//! The benchmark: a fixed crowd, a fixed camera flight and what the frames took.

/// Seconds left out at the start, while the device settles.
const WARM_UP: f32 = 3.0;
pub const CROWD: usize = 100;

pub struct Bench {
    length: f32,
    time: f32,
    frames: Vec<f32>,
    gpu: f64,
    cpu: f64,
    seen: u64,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub fps: f32,
    /// The average of the slowest hundredth of the frames, as frames per second.
    pub low: f32,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    pub gpu_ms: f32,
    pub cpu_ms: f32,
    /// Of the first and of the last quarter: they differ on a device that gets hot.
    pub first: f32,
    pub last: f32,
    pub seen: f32,
    pub seconds: f32,
    pub frames: usize,
    /// Frames of more than a fifth of a second: the window system holds the program up, for example with the screen off.
    pub stalls: usize,
}

fn fps(frames: &[f32]) -> f32 {
    frames.len() as f32 / frames.iter().sum::<f32>().max(1e-6)
}

impl Bench {
    pub fn new(length: f32) -> Bench {
        Bench { length, time: 0.0, frames: Vec::new(), gpu: 0.0, cpu: 0.0, seen: 0 }
    }

    /// 0 to 1.
    pub fn progress(&self) -> f32 {
        (self.time / (self.length + WARM_UP)).min(1.0)
    }

    /// Takes the time of a frame in seconds; the report once it is over.
    pub fn add(&mut self, frame: f32, stats: &ruster::Stats) -> Option<Report> {
        self.time += frame;
        if self.time < WARM_UP {
            return None;
        }
        self.frames.push(frame);
        self.gpu += stats.gpu_ms as f64;
        self.cpu += stats.cpu_ms as f64;
        self.seen += stats.characters as u64;
        (self.time >= self.length + WARM_UP).then(|| self.report())
    }

    fn report(&self) -> Report {
        let mut sorted = self.frames.clone();
        sorted.sort_by(f32::total_cmp);
        let count = sorted.len();
        let at = |share: f32| sorted[((count - 1) as f32 * share).round() as usize] * 1000.0;
        let quarter = (count / 4).max(1);
        Report {
            fps: fps(&self.frames),
            low: fps(&sorted[count - (count / 100).max(1)..]),
            p50: at(0.5),
            p95: at(0.95),
            p99: at(0.99),
            gpu_ms: (self.gpu / count as f64) as f32,
            cpu_ms: (self.cpu / count as f64) as f32,
            first: fps(&self.frames[..quarter]),
            last: fps(&self.frames[count - quarter..]),
            seen: self.seen as f32 / count as f32,
            seconds: self.frames.iter().sum(),
            frames: count,
            stalls: self.frames.iter().filter(|f| **f > 0.2).count(),
        }
    }
}

impl Report {
    pub fn json(&self, gpu: &str, backend: &str, size: (u32, u32), count: usize, settings: ruster::Settings) -> String {
        let clean = |s: &str| s.replace(['"', '\\'], " ");
        format!(
            concat!(
                "{{\n  \"version\": \"{}\",\n  \"system\": \"{} {}\",\n  \"gpu\": \"{}\",\n  \"backend\": \"{}\",\n",
                "  \"width\": {},\n  \"height\": {},\n  \"characters\": {},\n  \"characters_in_view\": {:.1},\n",
                "  \"shadows\": {},\n  \"msaa\": {},\n  \"lod\": {},\n",
                "  \"seconds\": {:.1},\n  \"frames\": {},\n  \"stalls\": {},\n  \"fps\": {:.1},\n  \"fps_slowest_hundredth\": {:.1},\n",
                "  \"ms_p50\": {:.2},\n  \"ms_p95\": {:.2},\n  \"ms_p99\": {:.2},\n  \"gpu_ms\": {:.2},\n  \"cpu_ms\": {:.2},\n",
                "  \"fps_first_quarter\": {:.1},\n  \"fps_last_quarter\": {:.1}\n}}\n"
            ),
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            clean(gpu),
            clean(backend),
            size.0,
            size.1,
            count,
            self.seen,
            settings.shadows,
            settings.msaa,
            settings.lod,
            self.seconds,
            self.frames,
            self.stalls,
            self.fps,
            self.low,
            self.p50,
            self.p95,
            self.p99,
            self.gpu_ms,
            self.cpu_ms,
            self.first,
            self.last,
        )
    }
}
