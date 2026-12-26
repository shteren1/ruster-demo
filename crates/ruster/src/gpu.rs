use anyhow::{anyhow, Result};

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    /// Whether the GPU can time a render pass.
    pub times: bool,
}

impl Gpu {
    pub async fn open(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Gpu> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
            .map_err(|e| anyhow!("no usable GPU: {e}"))?;
        let info = adapter.get_info();
        let times = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("ruster"),
                required_features: if times { wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() },
                // What OpenGL ES 3.0 offers, so nothing here can come to need more by accident.
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..Default::default()
            })
            .await
            .map_err(|e| anyhow!("the GPU did not open: {e}"))?;
        log::info!("{} on {:?}, pass times: {times}", info.name, info.backend);
        Ok(Gpu { adapter, device, queue, info, times })
    }
}
