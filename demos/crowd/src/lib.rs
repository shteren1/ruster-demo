//! Two armies in an arena: how many animated characters can this device draw?

pub mod app;
pub mod arena;
pub mod battle;
pub mod bench;
pub mod cast;
pub mod world;

#[cfg(target_os = "android")]
mod android {
    use std::ffi::CString;
    use std::io::Read;

    use anyhow::{anyhow, Result};
    use winit::platform::android::activity::AndroidApp;
    use winit::platform::android::EventLoopBuilderExtAndroid;

    struct Package(AndroidApp);

    impl ruster::Files for Package {
        fn read(&self, path: &str) -> Result<Vec<u8>> {
            let name = CString::new(path)?;
            let mut file = self.0.asset_manager().open(&name).ok_or_else(|| anyhow!("{path} is not in the package"))?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(bytes)
        }
    }

    /// What `adb shell setprop debug.crowd "seconds=60 count=200"` asks of the next start: a benchmark of 60 seconds. Also
    /// `present=0`, `vsync=1`, `backend=gl` and `lod=0`.
    fn ask(options: &mut crate::app::Options) {
        extern "C" {
            fn __system_property_get(name: *const std::ffi::c_char, value: *mut std::ffi::c_char) -> i32;
        }
        let mut value = [0u8; 92];
        // SAFETY: the name ends with a zero, and 92 bytes are the most a property has.
        let length = unsafe { __system_property_get(c"debug.crowd".as_ptr(), value.as_mut_ptr().cast()) };
        let asked = std::str::from_utf8(&value[..length.max(0) as usize]).unwrap_or_default();
        for (key, value) in asked.split_whitespace().filter_map(|a| a.split_once('=')) {
            match key {
                "count" => options.count = value.parse().unwrap_or(options.count),
                "seconds" => options.bench = value.parse().ok().filter(|s| *s > 0.0),
                "vsync" => options.bench_vsync = value == "1",
                "present" => options.present = value != "0",
                "backend" if value == "gl" => options.backends = wgpu::Backends::GL,
                "lod" => options.settings.lod = value != "0",
                _ => {}
            }
        }
    }

    #[no_mangle]
    fn android_main(app: AndroidApp) {
        android_logger::init_once(
            android_logger::Config::default().with_tag("ruster").with_max_level(log::LevelFilter::Info),
        );
        let mut options = crate::app::Options {
            count: crate::bench::CROWD,
            bench: None,
            vsync: true,
            bench_vsync: false,
            present: true,
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            settings: Default::default(),
            size: (0, 0),
            results: app.external_data_path().map(|p| p.join("benchmark.json")),
        };
        ask(&mut options);
        let run = || -> Result<()> {
            let events = winit::event_loop::EventLoop::builder().with_android_app(app.clone()).build()?;
            crate::app::run(events, options, Box::new(Package(app.clone())))
        };
        if let Err(e) = run() {
            log::error!("{e:#}");
        }
    }
}
