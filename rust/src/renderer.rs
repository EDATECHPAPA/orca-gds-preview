use bytemuck::{Pod, Zeroable};

use crate::spatial::MeshInstance;
#[cfg(target_arch = "wasm32")]
use crate::spatial::{CompiledLayout, CompiledView};
#[cfg(target_arch = "wasm32")]
use crate::tessellate::GpuVertex;

pub const MAX_GPU_LAYERS: usize = 512;
pub const VISIBILITY_VECS: usize = MAX_GPU_LAYERS / 128; // 4 vec4<u32> = 512 bits
pub const LAYER_PACKED_VECS: usize = MAX_GPU_LAYERS / 4; // 128 vec4<u32> = 512 packed RGBA8 u32s
pub const DEFAULT_FILL_ALPHA: f32 = 0.35;
pub const DEFAULT_OUTLINE_ALPHA: f32 = 1.0;
pub const DEFAULT_CELL_BOX_FILL_RGB: [u8; 3] = [0x78, 0xb7, 0xff];
pub const DEFAULT_CELL_BOX_FILL_ALPHA: f32 = 0.12;
pub const DEFAULT_CELL_BOX_OUTLINE_RGB: [u8; 3] = [0x78, 0xb7, 0xff];
pub const DEFAULT_CELL_BOX_OUTLINE_ALPHA: f32 = 0.92;

/// Default palette matching `editor/render.ts`.
pub const DEFAULT_PALETTE: [[u8; 3]; 8] = [
    [0x59, 0xc3, 0xff], // #59c3ff
    [0xff, 0xbf, 0x69], // #ffbf69
    [0xec, 0x6f, 0xa6], // #ec6fa6
    [0x9b, 0xe5, 0x64], // #9be564
    [0xc3, 0x9b, 0xff], // #c39bff
    [0xff, 0x80, 0x66], // #ff8066
    [0x70, 0xdd, 0xd0], // #70ddd0
    [0xee, 0xe3, 0x6a], // #eee36a
];

pub const SHADER_WGSL: &str = include_str!("shader.wgsl");

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct CameraUniform {
    pub transform: [f32; 4],
}

#[inline]
pub fn pack_rgba8(r: u8, g: u8, b: u8, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | (a << 24)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LayerUniform {
    pub visibility: [[u32; 4]; VISIBILITY_VECS],
    pub fill_colors: [[u32; 4]; LAYER_PACKED_VECS],
    pub outline_colors: [[u32; 4]; LAYER_PACKED_VECS],
    pub flags: [u32; 4],
}

impl Default for LayerUniform {
    fn default() -> Self {
        let mut u = Self {
            visibility: [[u32::MAX; 4]; VISIBILITY_VECS],
            fill_colors: [[pack_rgba8(255, 255, 255, DEFAULT_FILL_ALPHA); 4]; LAYER_PACKED_VECS],
            outline_colors: [[pack_rgba8(255, 255, 255, DEFAULT_OUTLINE_ALPHA); 4];
                LAYER_PACKED_VECS],
            flags: [0; 4],
        };
        u.apply_default_palette(false);
        u
    }
}

impl LayerUniform {
    pub fn apply_default_palette(&mut self, surface_is_srgb: bool) {
        self.flags[0] = u32::from(surface_is_srgb);
        self.flags[1] = pack_rgba8(
            DEFAULT_CELL_BOX_FILL_RGB[0],
            DEFAULT_CELL_BOX_FILL_RGB[1],
            DEFAULT_CELL_BOX_FILL_RGB[2],
            DEFAULT_CELL_BOX_FILL_ALPHA,
        );
        self.flags[2] = pack_rgba8(
            DEFAULT_CELL_BOX_OUTLINE_RGB[0],
            DEFAULT_CELL_BOX_OUTLINE_RGB[1],
            DEFAULT_CELL_BOX_OUTLINE_RGB[2],
            DEFAULT_CELL_BOX_OUTLINE_ALPHA,
        );
        for i in 0..MAX_GPU_LAYERS {
            let [r, g, b] = DEFAULT_PALETTE[i % DEFAULT_PALETTE.len()];
            self.set_layer_style(
                i,
                [r, g, b],
                DEFAULT_FILL_ALPHA,
                [r, g, b],
                DEFAULT_OUTLINE_ALPHA,
            );
        }
    }

    pub fn set_layer_style(
        &mut self,
        layer_idx: usize,
        fill_rgb: [u8; 3],
        fill_alpha: f32,
        outline_rgb: [u8; 3],
        outline_alpha: f32,
    ) {
        if layer_idx >= MAX_GPU_LAYERS {
            return;
        }
        let vec_idx = layer_idx >> 2;
        let comp_idx = layer_idx & 3;
        self.fill_colors[vec_idx][comp_idx] =
            pack_rgba8(fill_rgb[0], fill_rgb[1], fill_rgb[2], fill_alpha);
        self.outline_colors[vec_idx][comp_idx] =
            pack_rgba8(outline_rgb[0], outline_rgb[1], outline_rgb[2], outline_alpha);
    }

    pub fn set_color_rgb8(
        &mut self,
        layer_idx: usize,
        r: u8,
        g: u8,
        b: u8,
        alpha: f32,
        surface_is_srgb: bool,
    ) {
        self.flags[0] = u32::from(surface_is_srgb);
        self.set_layer_style(
            layer_idx,
            [r, g, b],
            (DEFAULT_FILL_ALPHA * alpha).clamp(0.0, 1.0),
            [r, g, b],
            alpha.clamp(0.0, 1.0),
        );
    }

    pub fn fill_color_packed(&self, layer_idx: usize) -> u32 {
        let clamped = layer_idx.min(MAX_GPU_LAYERS - 1);
        self.fill_colors[clamped >> 2][clamped & 3]
    }

    pub fn outline_color_packed(&self, layer_idx: usize) -> u32 {
        let clamped = layer_idx.min(MAX_GPU_LAYERS - 1);
        self.outline_colors[clamped >> 2][clamped & 3]
    }

    pub fn set_layer_visible(&mut self, layer_idx: usize, visible: bool) {
        if layer_idx >= MAX_GPU_LAYERS {
            return;
        }
        let word_idx = layer_idx >> 5;
        let vec_idx = word_idx >> 2;
        let comp_idx = word_idx & 3;
        let bit = 1u32 << (layer_idx & 31);
        if visible {
            self.visibility[vec_idx][comp_idx] |= bit;
        } else {
            self.visibility[vec_idx][comp_idx] &= !bit;
        }
    }

    pub fn is_layer_visible(&self, layer_idx: usize) -> bool {
        let clamped = layer_idx.min(MAX_GPU_LAYERS - 1);
        let word_idx = clamped >> 5;
        let vec_idx = word_idx >> 2;
        let comp_idx = word_idx & 3;
        let bit = 1u32 << (clamped & 31);
        (self.visibility[vec_idx][comp_idx] & bit) != 0
    }

    pub fn set_all_visible(&mut self, visible: bool) {
        let fill = if visible { u32::MAX } else { 0 };
        self.visibility = [[fill; 4]; VISIBILITY_VECS];
    }
}

#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Per-instance GPU transform (24 bytes, all f32).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct GpuInstance {
    pub col0: [f32; 2],
    pub col1: [f32; 2],
    pub trans: [f32; 2],
}

/// Computes the floating-origin camera parameters and world-space culling AABB
/// matching `editor/render.ts` screen coordinates (`screen_x = ox + wx * scale`, `screen_y = oy - wy * scale`).
pub fn compute_camera(
    scale: f64,
    ox: f64,
    oy: f64,
    css_width: f64,
    css_height: f64,
) -> (CameraUniform, [f64; 2], [f64; 4]) {
    let w = css_width.max(1.0);
    let h = css_height.max(1.0);
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let view_cx = (w * 0.5 - ox) / s;
    let view_cy = (oy - h * 0.5) / s;
    let half_w = (w * 0.5) / s;
    let half_h = (h * 0.5) / s;

    let camera = CameraUniform {
        transform: [(2.0 * s / w) as f32, (2.0 * s / h) as f32, 0.0, 0.0],
    };
    let view_aabb = [
        view_cx - half_w,
        view_cy - half_h,
        view_cx + half_w,
        view_cy + half_h,
    ];
    (camera, [view_cx, view_cy], view_aabb)
}

/// Groups visible R-tree instances by `mesh_id` into contiguous `GpuInstance` ranges.
pub fn build_draw_batches(
    visible: &[&MeshInstance],
    view_center: [f64; 2],
    out_instances: &mut Vec<GpuInstance>,
    out_ranges: &mut Vec<(u32, std::ops::Range<u32>)>,
) {
    out_instances.clear();
    out_ranges.clear();
    if visible.is_empty() {
        return;
    }

    let mut sorted: Vec<&MeshInstance> = visible.to_vec();
    sorted.sort_unstable_by_key(|inst| inst.mesh_id);

    let mut current_mesh = sorted[0].mesh_id;
    let mut range_start = 0u32;

    for inst in sorted {
        if inst.mesh_id != current_mesh {
            let range_end = out_instances.len() as u32;
            out_ranges.push((current_mesh, range_start..range_end));
            current_mesh = inst.mesh_id;
            range_start = range_end;
        }
        out_instances.push(GpuInstance {
            col0: [inst.matrix[0] as f32, inst.matrix[1] as f32],
            col1: [inst.matrix[2] as f32, inst.matrix[3] as f32],
            trans: [
                (inst.matrix[4] - view_center[0]) as f32,
                (inst.matrix[5] - view_center[1]) as f32,
            ],
        });
    }
    let range_end = out_instances.len() as u32;
    out_ranges.push((current_mesh, range_start..range_end));
}

/// Parse `#rgb`, `#rrggbb`, or `#aarrggbb` hex color into RGB bytes.
pub fn parse_hex_color(hex: &str) -> Option<[u8; 3]> {
    let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    match s.len() {
        3 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()?;
            let g = u8::from_str_radix(&s[1..2], 16).ok()?;
            let b = u8::from_str_radix(&s[2..3], 16).ok()?;
            Some([r * 17, g * 17, b * 17])
        }
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some([r, g, b])
        }
        8 => {
            // KLayout #aarrggbb
            let r = u8::from_str_radix(&s[2..4], 16).ok()?;
            let g = u8::from_str_radix(&s[4..6], 16).ok()?;
            let b = u8::from_str_radix(&s[6..8], 16).ok()?;
            Some([r, g, b])
        }
        _ => None,
    }
}

#[cfg(target_arch = "wasm32")]
pub mod gpu {
    use super::*;
    use crate::tessellate::MeshBatch;
    use std::ops::Range;
    use web_sys::HtmlCanvasElement;

    struct GpuMesh {
        tri_vertex_buffer: Option<wgpu::Buffer>,
        tri_index_buffer: Option<wgpu::Buffer>,
        tri_index_count: u32,
        line_vertex_buffer: Option<wgpu::Buffer>,
        line_vertex_count: u32,
    }

    pub struct WgpuRenderer {
        backend: &'static str,
        surface: wgpu::Surface<'static>,
        device: wgpu::Device,
        queue: wgpu::Queue,
        config: wgpu::SurfaceConfiguration,
        surface_is_srgb: bool,
        fill_pipeline: wgpu::RenderPipeline,
        line_pipeline: wgpu::RenderPipeline,
        camera_buffer: wgpu::Buffer,
        layer_buffer: wgpu::Buffer,
        bind_group: wgpu::BindGroup,
        layer_uniform: LayerUniform,
        base_meshes: Vec<GpuMesh>,
        extra_meshes: Vec<GpuMesh>,
        instance_buffer: wgpu::Buffer,
        instance_capacity: usize,
        scratch_instances: Vec<GpuInstance>,
        scratch_ranges: Vec<(u32, Range<u32>)>,
        clear_color: wgpu::Color,
    }

    async fn init_backend(
        canvas: &HtmlCanvasElement,
        backends: wgpu::Backends,
    ) -> Result<(wgpu::Surface<'static>, wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
            .map_err(|e| format!("create_surface failed: {:?}", e))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .ok_or_else(|| "No compatible GPU adapter found.".to_string())?;
        let limits = if backends == wgpu::Backends::GL {
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
        } else {
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
        };
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("gds-preview-device"),
                    required_features: wgpu::Features::empty(),
                    required_limits: limits,
                },
                None,
            )
            .await
            .map_err(|e| format!("request_device failed: {:?}", e))?;
        Ok((surface, adapter, device, queue))
    }

    fn upload_mesh(device: &wgpu::Device, queue: &wgpu::Queue, batch: &MeshBatch) -> GpuMesh {
        let (tri_vertex_buffer, tri_index_buffer, tri_index_count) =
            if !batch.tri_vertices.is_empty() && !batch.tri_indices.is_empty() {
                let v_bytes = bytemuck::cast_slice(&batch.tri_vertices);
                let i_bytes = bytemuck::cast_slice(&batch.tri_indices);
                let vb = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gds-tri-vb"),
                    size: v_bytes.len().max(16) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&vb, 0, v_bytes);
                let ib = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gds-tri-ib"),
                    size: i_bytes.len().max(16) as u64,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&ib, 0, i_bytes);
                (Some(vb), Some(ib), batch.tri_indices.len() as u32)
            } else {
                (None, None, 0)
            };

        let (line_vertex_buffer, line_vertex_count) = if !batch.line_vertices.is_empty() {
            let l_bytes = bytemuck::cast_slice(&batch.line_vertices);
            let lb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gds-line-vb"),
                size: l_bytes.len().max(16) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&lb, 0, l_bytes);
            (Some(lb), batch.line_vertices.len() as u32)
        } else {
            (None, 0)
        };

        GpuMesh {
            tri_vertex_buffer,
            tri_index_buffer,
            tri_index_count,
            line_vertex_buffer,
            line_vertex_count,
        }
    }

    impl WgpuRenderer {
        /// Initializes `wgpu` on `canvas`, trying WebGPU first and automatically falling back to WebGL2.
        pub async fn new(
            canvas: HtmlCanvasElement,
            width: u32,
            height: u32,
        ) -> Result<Self, String> {
            let (backend, surface, adapter, device, queue) =
                match init_backend(&canvas, wgpu::Backends::BROWSER_WEBGPU).await {
                    Ok((s, a, d, q)) => ("webgpu", s, a, d, q),
                    Err(webgpu_err) => match init_backend(&canvas, wgpu::Backends::GL).await {
                        Ok((s, a, d, q)) => ("webgl2", s, a, d, q),
                        Err(webgl_err) => {
                            return Err(format!(
                                "GPU init failed (WebGPU: {}; WebGL2: {})",
                                webgpu_err, webgl_err
                            ));
                        }
                    },
                };

            let caps = surface.get_capabilities(&adapter);
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| !f.is_srgb())
                .or_else(|| caps.formats.first().copied())
                .ok_or_else(|| "Surface has no supported texture formats.".to_string())?;
            let surface_is_srgb = format.is_srgb();

            let alpha_mode = if caps
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
            {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else if caps
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
            {
                wgpu::CompositeAlphaMode::PostMultiplied
            } else {
                caps.alpha_modes
                    .first()
                    .copied()
                    .unwrap_or(wgpu::CompositeAlphaMode::Auto)
            };

            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: width.max(1),
                height: height.max(1),
                present_mode: wgpu::PresentMode::Fifo,
                alpha_mode,
                view_formats: vec![],
                desired_maximum_frame_latency: 2,
            };
            surface.configure(&device, &config);

            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("gds-shader"),
                source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
            });

            let camera_uniform = CameraUniform {
                transform: [1.0, 1.0, 0.0, 0.0],
            };
            let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gds-camera-ubo"),
                size: std::mem::size_of::<CameraUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&camera_buffer, 0, bytemuck::bytes_of(&camera_uniform));

            let mut layer_uniform = LayerUniform::default();
            layer_uniform.apply_default_palette(surface_is_srgb);
            let layer_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gds-layer-ubo"),
                size: std::mem::size_of::<LayerUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&layer_buffer, 0, bytemuck::bytes_of(&layer_uniform));

            let bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("gds-bgl"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::VERTEX,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::VERTEX,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                });

            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gds-bg"),
                layout: &bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: camera_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: layer_buffer.as_entire_binding(),
                    },
                ],
            });

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gds-pipeline-layout"),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });

            let vertex_buffers = [
                wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32,
                            offset: 8,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32,
                            offset: 12,
                            shader_location: 2,
                        },
                    ],
                },
                wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuInstance>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 3,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 8,
                            shader_location: 4,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 16,
                            shader_location: 5,
                        },
                    ],
                },
            ];

            let color_targets = [Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })];

            let fill_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("gds-fill-pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: "vs_main",
                    buffers: &vertex_buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: "fs_main",
                    targets: &color_targets,
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    unclipped_depth: false,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
            });

            let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("gds-line-pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: "vs_main",
                    buffers: &vertex_buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: "fs_main",
                    targets: &color_targets,
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::LineList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    unclipped_depth: false,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
            });

            let instance_capacity = 1024;
            let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gds-instance-vb"),
                size: (instance_capacity * std::mem::size_of::<GpuInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            Ok(Self {
                backend,
                surface,
                device,
                queue,
                config,
                surface_is_srgb,
                fill_pipeline,
                line_pipeline,
                camera_buffer,
                layer_buffer,
                bind_group,
                layer_uniform,
                base_meshes: Vec::new(),
                extra_meshes: Vec::new(),
                instance_buffer,
                instance_capacity,
                scratch_instances: Vec::with_capacity(instance_capacity),
                scratch_ranges: Vec::with_capacity(64),
                clear_color: wgpu::Color::TRANSPARENT,
            })
        }

        pub fn backend(&self) -> &'static str {
            self.backend
        }

        pub fn resize(&mut self, width: u32, height: u32) {
            let w = width.max(1);
            let h = height.max(1);
            if self.config.width != w || self.config.height != h {
                self.config.width = w;
                self.config.height = h;
                self.surface.configure(&self.device, &self.config);
            }
        }

        pub fn set_clear_color(&mut self, r: f64, g: f64, b: f64, a: f64) {
            self.clear_color = if self.surface_is_srgb {
                wgpu::Color {
                    r: srgb_to_linear(r as f32) as f64,
                    g: srgb_to_linear(g as f32) as f64,
                    b: srgb_to_linear(b as f32) as f64,
                    a,
                }
            } else {
                wgpu::Color { r, g, b, a }
            };
        }

        pub fn upload_layout_meshes(&mut self, compiled: &CompiledLayout) {
            self.base_meshes = compiled
                .meshes
                .iter()
                .map(|b| upload_mesh(&self.device, &self.queue, b))
                .collect();
            self.extra_meshes.clear();
            self.layer_uniform.apply_default_palette(self.surface_is_srgb);
            self.layer_uniform.set_all_visible(true);
            self.flush_layer_uniform();
        }

        pub fn upload_view_extra_meshes(&mut self, view: &CompiledView) {
            self.extra_meshes = view
                .extra_meshes
                .iter()
                .map(|b| upload_mesh(&self.device, &self.queue, b))
                .collect();
        }

        pub fn set_layer_visible(&mut self, layer_idx: usize, visible: bool) {
            self.layer_uniform.set_layer_visible(layer_idx, visible);
            self.flush_layer_uniform();
        }

        pub fn set_all_layers_visible(&mut self, visible: bool) {
            self.layer_uniform.set_all_visible(visible);
            self.flush_layer_uniform();
        }

        pub fn set_layer_color_hex(&mut self, layer_idx: usize, hex: &str) {
            if let Some([r, g, b]) = parse_hex_color(hex) {
                self.layer_uniform
                    .set_color_rgb8(layer_idx, r, g, b, 1.0, self.surface_is_srgb);
                self.flush_layer_uniform();
            }
        }

        pub fn set_layer_style_hex(
            &mut self,
            layer_idx: usize,
            fill_hex: &str,
            fill_opacity: f32,
            outline_hex: &str,
            outline_opacity: f32,
        ) {
            let fill_rgb = parse_hex_color(fill_hex)
                .or_else(|| parse_hex_color(outline_hex))
                .unwrap_or([255, 255, 255]);
            let outline_rgb = parse_hex_color(outline_hex).unwrap_or(fill_rgb);
            self.layer_uniform.set_layer_style(
                layer_idx,
                fill_rgb,
                fill_opacity,
                outline_rgb,
                outline_opacity,
            );
            self.flush_layer_uniform();
        }

        fn flush_layer_uniform(&self) {
            self.queue
                .write_buffer(&self.layer_buffer, 0, bytemuck::bytes_of(&self.layer_uniform));
        }

        fn get_mesh(&self, mesh_id: u32) -> Option<&GpuMesh> {
            let idx = mesh_id as usize;
            if idx < self.base_meshes.len() {
                Some(&self.base_meshes[idx])
            } else {
                self.extra_meshes.get(idx - self.base_meshes.len())
            }
        }

        fn ensure_instance_capacity(&mut self, needed: usize) {
            if needed > self.instance_capacity {
                let new_cap = needed.next_power_of_two().max(1024);
                self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gds-instance-vb"),
                    size: (new_cap * std::mem::size_of::<GpuInstance>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.instance_capacity = new_cap;
            }
        }

        pub fn clear(&mut self) -> Result<(), String> {
            let frame = match self.surface.get_current_texture() {
                Ok(f) => f,
                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                    self.surface.configure(&self.device, &self.config);
                    self.surface
                        .get_current_texture()
                        .map_err(|e| format!("surface error: {:?}", e))?
                }
                Err(e) => return Err(format!("surface error: {:?}", e)),
            };
            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("gds-clear-encoder"),
                });
            {
                let _rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("gds-clear-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(self.clear_color),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            self.queue.submit(Some(encoder.finish()));
            frame.present();
            Ok(())
        }

        /// Renders all R-tree-visible instanced geometry for `view` and returns the count of drawn instances.
        pub fn render(
            &mut self,
            view: &CompiledView,
            scale: f64,
            ox: f64,
            oy: f64,
            css_width: f64,
            css_height: f64,
        ) -> Result<u32, String> {
            let (camera, view_center, view_aabb) =
                compute_camera(scale, ox, oy, css_width, css_height);
            self.queue
                .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera));

            let visible = view.query_visible_instances(view_aabb);
            build_draw_batches(
                &visible,
                view_center,
                &mut self.scratch_instances,
                &mut self.scratch_ranges,
            );

            let drawn_instances = self.scratch_instances.len() as u32;
            if !self.scratch_instances.is_empty() {
                self.ensure_instance_capacity(self.scratch_instances.len());
                self.queue.write_buffer(
                    &self.instance_buffer,
                    0,
                    bytemuck::cast_slice(&self.scratch_instances),
                );
            }

            let frame = match self.surface.get_current_texture() {
                Ok(f) => f,
                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                    self.surface.configure(&self.device, &self.config);
                    self.surface
                        .get_current_texture()
                        .map_err(|e| format!("surface error: {:?}", e))?
                }
                Err(e) => return Err(format!("surface error: {:?}", e)),
            };
            let tex_view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());

            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("gds-render-encoder"),
                });
            {
                let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("gds-render-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &tex_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(self.clear_color),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });

                if !self.scratch_ranges.is_empty() {
                    rp.set_bind_group(0, &self.bind_group, &[]);
                    rp.set_vertex_buffer(1, self.instance_buffer.slice(..));

                    // Pass 1: filled triangles (boundary/box fills at 0.35 alpha, path strokes at 1.0 alpha)
                    rp.set_pipeline(&self.fill_pipeline);
                    for (mesh_id, range) in &self.scratch_ranges {
                        if let Some(mesh) = self.get_mesh(*mesh_id) {
                            if mesh.tri_index_count > 0 {
                                if let (Some(vb), Some(ib)) =
                                    (&mesh.tri_vertex_buffer, &mesh.tri_index_buffer)
                                {
                                    rp.set_vertex_buffer(0, vb.slice(..));
                                    rp.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                                    rp.draw_indexed(0..mesh.tri_index_count, 0, range.clone());
                                }
                            }
                        }
                    }

                    // Pass 2: crisp 1px outlines & path centerlines
                    rp.set_pipeline(&self.line_pipeline);
                    for (mesh_id, range) in &self.scratch_ranges {
                        if let Some(mesh) = self.get_mesh(*mesh_id) {
                            if mesh.line_vertex_count > 0 {
                                if let Some(lb) = &mesh.line_vertex_buffer {
                                    rp.set_vertex_buffer(0, lb.slice(..));
                                    rp.draw(0..mesh.line_vertex_count, range.clone());
                                }
                            }
                        }
                    }
                }
            }

            self.queue.submit(Some(encoder.finish()));
            frame.present();
            Ok(drawn_instances)
        }
    }
}
