use super::{camera_origin, Color, H, SPHERES, V, W};
use std::{error::Error, time::Duration};
use wgpu::util::DeviceExt;

pub(super) struct Tracer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    params: wgpu::Buffer,
    output: wgpu::Buffer,
    readback: wgpu::Buffer,
}

const BYTES: u64 = (W * H * 4) as u64;
const PARAM_BYTES: u64 = 16 + 32 * SPHERES.len() as u64;

impl Tracer {
    pub(super) async fn new() -> Result<(Self, wgpu::AdapterInfo), Box<dyn Error>> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await?;
        let feature = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        if !adapter.features().contains(feature) {
            return Err("Vulkan adapter does not advertise experimental ray queries".into());
        }
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features: feature,
                required_limits: wgpu::Limits {
                    max_blas_geometry_count: 1,
                    max_blas_primitive_count: SPHERES.len() as u32,
                    max_tlas_instance_count: 1,
                    max_acceleration_structures_per_shader_stage: 1,
                    max_buffers_and_acceleration_structures_per_shader_stage: 3,
                    ..wgpu::Limits::default()
                },
                // SAFETY: This isolated example opts into wgpu's experimental
                // driver path only after checking the adapter's advertised feature.
                experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
                ..Default::default()
            })
            .await?;
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut bounds = Vec::new();
        for (V(x, y, z), r, _) in SPHERES {
            bounds.extend(
                [x - r, y - r, z - r, x + r, y + r, z + r]
                    .into_iter()
                    .flat_map(f32::to_le_bytes),
            );
        }
        let aabbs = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &bounds,
            usage: wgpu::BufferUsages::BLAS_INPUT,
        });
        let size = wgpu::BlasAABBGeometrySizeDescriptor {
            primitive_count: SPHERES.len() as u32,
            flags: wgpu::AccelerationStructureGeometryFlags::empty(),
        };
        let blas = device.create_blas(
            &wgpu::CreateBlasDescriptor {
                label: None,
                flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            },
            wgpu::BlasGeometrySizeDescriptors::AABBs {
                descriptors: vec![size.clone()],
            },
        );
        let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: None,
            max_instances: 1,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });
        tlas[0] = Some(wgpu::TlasInstance::new(
            &blas,
            [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            0,
            255,
        ));
        let mut commands = device.create_command_encoder(&Default::default());
        commands.build_acceleration_structures(
            [&wgpu::BlasBuildEntry {
                blas: &blas,
                geometry: wgpu::BlasGeometries::AabbGeometries(vec![wgpu::BlasAabbGeometry {
                    size: &size,
                    stride: 24,
                    aabb_buffer: &aabbs,
                    primitive_offset: 0,
                }]),
            }],
            [&tlas],
        );
        queue.submit([commands.finish()]);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ray viewport query"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("ray_query.wgsl")
                    .replace(
                        "const BIAS",
                        &format!("const WIDTH = {W}u; const HEIGHT = {H}u;\nconst BIAS"),
                    )
                    .into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as U;
        let params = buffer(PARAM_BYTES, U::UNIFORM | U::COPY_DST);
        let output = buffer(BYTES, U::STORAGE | U::COPY_SRC);
        let readback = buffer(BYTES, U::MAP_READ | U::COPY_DST);
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::AccelerationStructure(&tlas),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        if let Some(error) = validation.pop().await {
            return Err(error.into());
        }
        Ok((
            Self {
                device,
                queue,
                pipeline,
                bindings,
                params,
                output,
                readback,
            },
            info,
        ))
    }

    pub(super) fn trace(&self, camera: bool) -> Result<Vec<Color>, Box<dyn Error>> {
        let V(x, y, z) = camera_origin(camera);
        let mut uniform = Vec::with_capacity(PARAM_BYTES as usize);
        uniform.extend([x, y, z, 0.0].into_iter().flat_map(f32::to_le_bytes));
        for (V(x, y, z), radius, V(r, g, b)) in SPHERES {
            uniform.extend(
                [x, y, z, radius, r, g, b, 0.0]
                    .into_iter()
                    .flat_map(f32::to_le_bytes),
            );
        }
        self.queue.write_buffer(&self.params, 0, &uniform);
        let mut commands = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = commands.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.dispatch_workgroups(W.div_ceil(8) as u32, H.div_ceil(8) as u32, 1);
        }
        commands.copy_buffer_to_buffer(&self.output, 0, &self.readback, 0, BYTES);
        let submission = self.queue.submit([commands.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        let slice = self.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(5)),
        })?;
        rx.recv_timeout(Duration::from_secs(1))??;
        let colors = slice
            .get_mapped_range()?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| Color::rgb(p[2], p[1], p[0]))
            .collect();
        self.readback.unmap();
        Ok(colors)
    }
}
