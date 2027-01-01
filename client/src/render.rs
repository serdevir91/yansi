//! wgpu presenter: uploads I420 planes and converts BT.709 limited-range YUV
//! to RGB in a fragment shader, letterboxed to the window.

use anyhow::{Context, Result};
use std::sync::Arc;
use winit::window::Window;

pub struct YuvFrame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub y_stride: u32,
    pub uv_stride: u32,
    pub capture_us: u64,
    pub decode_us: u64,
}

struct Planes {
    w: u32,
    h: u32,
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    bind: wgpu::BindGroup,
}

/// egui output to draw on top of the video.
pub struct UiPaint {
    pub prims: Vec<egui::ClippedPrimitive>,
    pub textures: egui::TexturesDelta,
    pub ppp: f32,
}

pub struct Renderer {
    pub window: Arc<Window>,
    egui: egui_wgpu::Renderer,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    planes: Option<Planes>,
}

const SHADER: &str = r#"
struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var o: VsOut;
    o.pos = vec4(p[i], 0.0, 1.0);
    o.uv = vec2((p[i].x + 1.0) * 0.5, 1.0 - (p[i].y + 1.0) * 0.5);
    return o;
}

@group(0) @binding(0) var ty: texture_2d<f32>;
@group(0) @binding(1) var tu: texture_2d<f32>;
@group(0) @binding(2) var tv: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;

@fragment
fn fs(i: VsOut) -> @location(0) vec4<f32> {
    let y = (textureSample(ty, smp, i.uv).r - 16.0 / 255.0) * (255.0 / 219.0);
    let u = (textureSample(tu, smp, i.uv).r - 128.0 / 255.0) * (255.0 / 224.0);
    let v = (textureSample(tv, smp, i.uv).r - 128.0 / 255.0) * (255.0 / 224.0);
    var rgb = vec3(y + 1.5748 * v, y - 0.1873 * u - 0.4681 * v, y + 1.8556 * u);
    rgb = clamp(rgb, vec3(0.0), vec3(1.0));
    LINEARIZE
    return vec4(rgb, 1.0);
}
"#;

impl Renderer {
    pub fn new(window: Arc<Window>, vsync: bool) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.clone())?;
        let pick = |fallback: bool| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: fallback,
                ..Default::default()
            }))
        };
        // No usable GPU (VMs, Remote Desktop, broken drivers): use the software adapter (WARP).
        let adapter = pick(false).or_else(|_| pick(true)).context("no GPU adapter")?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("surface unsupported")?;
        // Prefer a non-sRGB target: the decoded values are already gamma-encoded.
        let format = caps.formats.iter().copied().find(|f| f.remove_srgb_suffix() == *f).unwrap_or(config.format);
        config.format = format;
        config.present_mode = if vsync {
            wgpu::PresentMode::Fifo
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);

        let linearize = if format.remove_srgb_suffix() != format { "rgb = pow(rgb, vec3(2.2));" } else { "" };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yuv"),
            source: wgpu::ShaderSource::Wgsl(SHADER.replace("LINEARIZE", linearize).into()),
        });
        let tex_entry = |b| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yuv"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let egui = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
        Ok(Self { window, egui, surface, device, queue, config, pipeline, layout, sampler, planes: None })
    }

    /// Size of the last decoded picture.
    pub fn picture(&self) -> Option<(u32, u32)> {
        self.planes.as_ref().map(|p| (p.w, p.h))
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
    }

    fn plane(&self, w: u32, h: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    pub fn upload(&mut self, f: &YuvFrame) {
        let (cw, ch) = (f.width.div_ceil(2), f.height.div_ceil(2));
        if self.planes.as_ref().is_none_or(|p| p.w != f.width || p.h != f.height) {
            let y = self.plane(f.width, f.height);
            let u = self.plane(cw, ch);
            let v = self.plane(cw, ch);
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view(&y)) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view(&u)) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view(&v)) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            });
            self.planes = Some(Planes { w: f.width, h: f.height, y, u, v, bind });
        }
        let p = self.planes.as_ref().unwrap();
        let write = |t: &wgpu::Texture, data: &[u8], stride: u32, w: u32, h: u32| {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        };
        write(&p.y, &f.y, f.y_stride, f.width, f.height);
        write(&p.u, &f.u, f.uv_stride, cw, ch);
        write(&p.v, &f.v, f.uv_stride, cw, ch);
    }

    /// Forget the last video frame (back to the launcher).
    pub fn clear_video(&mut self) {
        self.planes = None;
    }

    /// Letterboxed video rectangle in window pixels: (x, y, w, h).
    pub fn video_rect(&self) -> (f32, f32, f32, f32) {
        let (ww, wh) = (self.config.width as f32, self.config.height as f32);
        let Some(p) = &self.planes else { return (0.0, 0.0, ww, wh) };
        let s = (ww / p.w as f32).min(wh / p.h as f32);
        let (w, h) = (p.w as f32 * s, p.h as f32 * s);
        (((ww - w) / 2.0).floor(), ((wh - h) / 2.0).floor(), w.floor(), h.floor())
    }

    pub fn draw(&mut self, ui: Option<UiPaint>) {
        // Texture updates must never be lost, even when no surface frame is available.
        if let Some(ui) = &ui {
            for (id, deltas) in &ui.textures.set {
                for delta in deltas.iter() {
                    self.egui.update_texture(&self.device, &self.queue, *id, delta);
                }
            }
        }
        self.draw_inner(ui.as_ref());
        if let Some(mut ui) = ui {
            for id in &ui.textures.free {
                self.egui.free_texture(id);
            }
            // Mark the deltas as applied (egui asserts this on drop in debug builds).
            ui.textures.clear();
        }
    }

    fn draw_inner(&mut self, ui: Option<&UiPaint>) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(p) = &self.planes {
                let (x, y, w, h) = self.video_rect();
                if w >= 1.0 && h >= 1.0 {
                    rp.set_viewport(x, y, w, h, 0.0, 1.0);
                    rp.set_pipeline(&self.pipeline);
                    rp.set_bind_group(0, &p.bind, &[]);
                    rp.draw(0..3, 0..1);
                }
            }
        }
        let mut extra = Vec::new();
        if let Some(ui) = ui {
            let sd = egui_wgpu::ScreenDescriptor { size_in_pixels: [self.config.width, self.config.height], pixels_per_point: ui.ppp };
            extra = self.egui.update_buffers(&self.device, &self.queue, &mut enc, &ui.prims, &sd);
            let rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            self.egui.render(&mut rp.forget_lifetime(), &ui.prims, &sd);
        }
        extra.push(enc.finish());
        self.queue.submit(extra);
        self.window.pre_present_notify();
        self.queue.present(frame);
    }
}
