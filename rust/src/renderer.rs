//! Offscreen wgpu renderer (mirrors src/render/renderer.ts) using the same WGSL shaders.
//! The device and scene stay loaded between frames; animation frames upload only what moved.

use crate::hdr::Environment;
use crate::scene::{Grid, GridBox};
use crate::settings::{Frame, Post};
use wgpu::util::DeviceExt;

// The shaders live in rust/shaders/*.wgsl: the single copy, which the web app reads too
// (src/render/shaders/*.wgsl.ts import the same files).
const PATHTRACE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/pathtrace.wgsl"));
pub(crate) const PRESENT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/present.wgsl"));
const BLOOM: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/bloom.wgsl"));
const DENOISE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/denoise.wgsl"));
/// The Model view's own half (focus, selection, shading and entry point); not a whole shader.
const PREVIEW_MAIN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/preview.wgsl"));
/// The voxel shapes other than the cube: the rest of the path tracer's shader.
const SHAPES: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/shapes.wgsl"));
/// Which parts of the grid are near a voxel, for two of the shapes.
const NEAR: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/near.wgsl"));
/// The present pass with a transparent background.
pub(crate) const PRESENT_ALPHA: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/present_alpha.wgsl"));
/// The render passes' entry point: the rest of the path tracer's shader, for them.
const PASSES: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/passes.wgsl"));
/// Where the path tracer's shared part (header, bindings, voxel traversal) ends.
const PREVIEW_MARK: &str = "// ---------- materials ----------";

/// The Model view shader: the path tracer up to its materials section, then preview.wgsl, so
/// both views always agree on the scene and the camera (PREVIEW_WGSL in preview.wgsl.ts).
fn preview_wgsl() -> String {
    let head = &PATHTRACE[..PATHTRACE.find(PREVIEW_MARK).expect("pathtrace.wgsl: materials marker missing")];
    format!("{head}{PREVIEW_MAIN}")
}

/// The whole path tracer: one shader for every voxel shape. Which shape is the constant SHAPE of
/// the pipeline (`shape_pipeline`).
pub(crate) fn pathtrace_wgsl() -> String {
    format!("{PATHTRACE}{SHAPES}")
}

/// The render passes' shader: the path tracer's, with passes.wgsl's entry point.
fn passes_wgsl() -> String {
    format!("{PATHTRACE}{SHAPES}{PASSES}")
}

/// Which path tracer: the voxel shape (an index into `settings::SHAPES`), MATTE (0 an ordinary
/// background, 1 transparent, 2 with the shadow catcher), whether any object has a render flag, and
/// whether there are grid lines.
type Variant = (usize, u32, bool, bool);

/// The path tracer for one variant. Each has its own pipeline, so the GPU's compiler drops
/// everything the others need: cubes cost what they did before there were shapes, and nothing is
/// paid for transparency or object flags while they aren't used.
fn trace_pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, (shape, matte, flags, grid): Variant) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("pathtrace"),
        layout: None,
        module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions { constants: &[("SHAPE", shape as f64), ("MATTE", matte as f64), ("OBJECT_FLAGS", flags as u32 as f64), ("GRID", grid as u32 as f64)], ..Default::default() },
        cache: None,
    })
}

/// Every shader exactly as it is handed to the GPU, by name.
pub fn shader_sources() -> [(&'static str, String); 12] {
    [
        ("pathtrace", pathtrace_wgsl()),
        ("near", NEAR.to_string()),
        ("present", PRESENT.to_string()),
        ("bloom", BLOOM.to_string()),
        ("denoise", DENOISE.to_string()),
        ("preview", preview_wgsl()),
        ("present alpha", PRESENT_ALPHA.to_string()),
        ("passes", passes_wgsl()),
        ("guide", crate::look::guide_wgsl(&pathtrace_wgsl())),
        ("lines", crate::look::LINES.to_string()),
        ("tone", crate::look::TONE.to_string()),
        ("finish", crate::look::FINISH.to_string()),
    ]
}

const DENOISE_PASSES: usize = 5;
pub(crate) const PARAMS_BYTES: u64 = 28 * 16;

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_name: String,
    /// The path tracer by variant: plain cubes from the start, the others the first time they are
    /// used.
    trace: std::collections::HashMap<Variant, wgpu::ComputePipeline>,
    trace_module: wgpu::ShaderModule,
    /// What the shaped voxels' surfaces are read from (shape_table.rs), for the material table.
    pub(crate) shape_table: wgpu::Buffer,
    /// near.wgsl's pass and its size uniform, and what it wrote: made the first time a shape that
    /// needs it is rendered, and again after the voxels change (`near_stale`).
    near_pass: Option<(wgpu::ComputePipeline, wgpu::Buffer)>,
    pub(crate) near: wgpu::Buffer,
    near_stale: bool,
    present: wgpu::RenderPipeline,
    bloom_prep: wgpu::ComputePipeline,
    bloom_blur: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    post: wgpu::Buffer,
    /// One per bloom pass: prep, then (blur across, blur down, add) per level.
    bloom_uniforms: Vec<wgpu::Buffer>,
    bloom_acc: wgpu::ComputePipeline,
    pub(crate) materials: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// Voxel bricks and the brick map pointing into them (see scene::Grid).
    pub(crate) pool: Option<wgpu::Buffer>,
    /// Bytes of `pool` the bricks may use. While `flagged` (some object has a render flag), a
    /// quarter as much again follows: the voxels' flags (Grid::flags).
    pool_room: u64,
    pub(crate) flagged: bool,
    pub(crate) brick_tex: Option<wgpu::Texture>,
    env_tex: wgpu::Texture,
    env_table: wgpu::Buffer,
    env_sample: [u32; 2],
    /// Glowing voxels the tracer aims at (Grid::lamps), and the material table they were found with.
    lamps: wgpu::Buffer,
    /// The grid's glowing voxels with an open face and their powers (Grid::lamp_cells), so the
    /// lamp list can be made again without them below the ground when the ground moves.
    lamp_cells: (Vec<[f32; 3]>, Vec<f32>),
    /// Grid z below which the path tracer leaves voxels out (`ground_cut`); the lamp list was
    /// made for it.
    cut: u32,
    /// Magic Mirror's lights (lights::pack), appended to the lamp list.
    lights: Vec<f32>,
    material_table: Vec<f32>,
    pub(crate) accum: Option<wgpu::Buffer>,
    // Denoiser (see src/render/shaders/denoise.wgsl.ts): first-hit guides and two ping-pong buffers.
    pub(crate) feat: Option<wgpu::Buffer>,
    ping_a: Option<wgpu::Buffer>,
    ping_b: Option<wgpu::Buffer>,
    dn_layout: wgpu::BindGroupLayout,
    dn_prep: wgpu::ComputePipeline,
    dn_atrous: wgpu::ComputePipeline,
    dn_finish: wgpu::ComputePipeline,
    dn_uniforms: Vec<wgpu::Buffer>,
    bloom_a: Option<wgpu::Texture>,
    bloom_b: Option<wgpu::Texture>,
    /// The bloom sum, ping-ponged; the last level always lands in `bloom_d`.
    bloom_c: Option<wgpu::Texture>,
    bloom_d: Option<wgpu::Texture>,
    /// Where a level is blurred to when the level before it must be kept (see `bloom_steps`).
    bloom_e: Option<wgpu::Texture>,
    target: Option<wgpu::Texture>,
    // Model view (preview.wgsl.ts): one flat-shaded pass at the window's size.
    preview: wgpu::ComputePipeline,
    preview_params: wgpu::Buffer,
    /// The Model view's selected voxels (preview.wgsl.ts `sel`).
    selection: wgpu::Buffer,
    /// The selection and focus-mask parts of `selection` (see `cell_block`).
    sel_block: Vec<u32>,
    focus_block: Vec<u32>,
    focus: wgpu::Buffer,
    preview_buf: Option<wgpu::Buffer>,
    model_target: Option<wgpu::Texture>,
    pub model_width: u32,
    pub model_height: u32,
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub(crate) grid_origin: [i32; 3],
    pub(crate) grid_dims: [usize; 3],
    /// MATTE of what is being traced (see `Variant`).
    pub(crate) matte: u32,
    /// What only a transparent background needs, made the first time there is one.
    alpha: Option<AlphaPasses>,
    /// The shadow catcher's image, denoised in a pair of buffers of its own; the first is what is
    /// presented.
    shadow: Option<[wgpu::Buffer; 2]>,
    /// The render passes: their pipelines by shape and flags, and their buffers (see `trace_pass`).
    pass_module: Option<wgpu::ShaderModule>,
    pass_pipelines: std::collections::HashMap<(usize, bool), wgpu::ComputePipeline>,
    pass_buffers: Option<[wgpu::Buffer; 2]>,
    /// The looks (look.rs), made the first time one is on, and the present passes into the picture
    /// they carry on from.
    pub(crate) look: Option<crate::look::LookPasses>,
    pub(crate) present_half: Option<wgpu::RenderPipeline>,
    pub(crate) present_alpha_half: Option<wgpu::RenderPipeline>,
    /// Goes up whenever the voxels, their materials or their objects change.
    pub(crate) changes: u64,
    /// The voxels have changed since `set_objects`.
    pub(crate) objects_stale: bool,
}

/// The pipelines for a transparent background.
struct AlphaPasses {
    present: wgpu::RenderPipeline,
    post: wgpu::Buffer,
    /// The denoiser for the picture (MATTE 1) and for the shadow catcher's (MATTE 2): its first
    /// pass, the one that is repeated, and its last.
    denoise: [[wgpu::ComputePipeline; 3]; 2],
}

/// What `Renderer::read_passes` gives: per pixel [albedo, samples that met something], [normal,
/// depth], each summed over those samples.
pub type PassSums = Vec<[f32; 4]>;

pub(crate) fn shader(device: &wgpu::Device, label: &str, code: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(code.into()) })
}

impl Renderer {
    /// Open the GPU on its own (the worker and the command-line renderer).
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("magic-prism"),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| format!("can't open GPU device: {e}"))?;
        Ok(Self::with_device(device, queue, format!("{} ({:?})", info.name, info.backend)))
    }

    /// Use a device someone else opened (the app shares the window's device, so its renders
    /// can be drawn straight into the UI).
    pub fn with_device(device: wgpu::Device, queue: wgpu::Queue, adapter_name: String) -> Self {

        let pt = shader(&device, "pathtrace", &pathtrace_wgsl());
        let trace = trace_pipeline(&device, &pt, (0, 0, false, false));
        let pr = shader(&device, "present", PRESENT);
        let present = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present"),
            layout: None,
            vertex: wgpu::VertexState { module: &pr, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &pr,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bl = shader(&device, "bloom", BLOOM);
        let compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &bl,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let bloom_prep = compute("prep");
        let pv = shader(&device, "preview", &preview_wgsl());
        let preview = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("preview"),
            layout: None,
            module: &pv,
            entry_point: Some("preview"),
            compilation_options: Default::default(),
            cache: None,
        });
        let bloom_blur = compute("blur");

        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let dn_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("denoise"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                storage(1, true),
                storage(2, true),
                storage(3, true),
                storage(4, false),
            ],
        });
        let dn_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("denoise"), bind_group_layouts: &[Some(&dn_layout)], ..Default::default() });
        let dn = shader(&device, "denoise", DENOISE);
        let dn_pipe = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&dn_pipeline_layout),
                module: &dn,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (dn_prep, dn_atrous, dn_finish) = (dn_pipe("prep"), dn_pipe("atrous"), dn_pipe("finish"));

        let uniform = |size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
        };
        let params = uniform(PARAMS_BYTES);
        let preview_params = uniform(PARAMS_BYTES);
        let selection = device.create_buffer(&wgpu::BufferDescriptor { label: Some("selection"), size: 64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let focus = uniform(32);
        let post = uniform(32);
        let bloom_uniforms: Vec<wgpu::Buffer> = (0..1 + 3 * BLOOM_LEVELS).map(|_| uniform(48)).collect();
        let bloom_acc = compute("accumulate");
        let dn_uniforms = (0..DENOISE_PASSES + 2).map(|_| uniform(32)).collect();
        let materials = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("materials"),
            size: 256 * 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut r = Renderer {
            env_tex: Self::make_env_texture(&device, &queue, 1, 1, &[0u16; 4]),
            env_table: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("env table"),
                contents: bytemuck::cast_slice(&[0f32; 4]),
                usage: wgpu::BufferUsages::STORAGE,
            }),
            lights: vec![],
            lamps: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lamps"),
                contents: bytemuck::cast_slice(&[0f32; 4]),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            }),
            shape_table: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("shapes"),
                contents: bytemuck::cast_slice(&crate::shape_table::shape_table(&[])),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            }),
            near_pass: None,
            near: Self::near_buffer(&device, 1),
            near_stale: true,
            material_table: vec![],
            lamp_cells: (vec![], vec![]),
            cut: 0,
            device,
            queue,
            adapter_name,
            trace: [((0, 0, false, false), trace)].into(),
            trace_module: pt,
            present,
            bloom_prep,
            bloom_blur,
            params,
            post,
            bloom_uniforms,
            bloom_acc,
            materials,
            sampler,
            pool: None,
            pool_room: 0,
            flagged: false,
            brick_tex: None,
            env_sample: [0, 0],
            accum: None,
            feat: None,
            ping_a: None,
            ping_b: None,
            dn_layout,
            dn_prep,
            dn_atrous,
            dn_finish,
            dn_uniforms,
            bloom_a: None,
            bloom_b: None,
            bloom_c: None,
            bloom_d: None,
            bloom_e: None,
            target: None,
            preview,
            preview_params,
            selection,
            sel_block: cell_block(&[]),
            focus_block: vec![],
            focus,
            preview_buf: None,
            model_target: None,
            model_width: 0,
            model_height: 0,
            width: 0,
            height: 0,
            samples: 0,
            grid_origin: [0; 3],
            grid_dims: [1; 3],
            matte: 0,
            alpha: None,
            shadow: None,
            pass_module: None,
            pass_pipelines: Default::default(),
            pass_buffers: None,
            look: None,
            present_half: None,
            present_alpha_half: None,
            changes: 0,
            objects_stale: true,
        };
        r.samples = 0;
        r
    }

    fn near_buffer(device: &wgpu::Device, bricks: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("near"), size: bricks as u64 * 8, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false })
    }

    /// Work out which parts of the grid are near a voxel (near.wgsl), if that has changed.
    pub(crate) fn update_near(&mut self) {
        if !std::mem::take(&mut self.near_stale) {
            return;
        }
        let b = self.grid_dims.map(|d| d.div_ceil(8));
        let n = b[0] * b[1] * b[2];
        if self.near.size() != n as u64 * 8 {
            self.near = Self::near_buffer(&self.device, n);
        }
        let device = &self.device;
        let (pipeline, size) = self.near_pass.get_or_insert_with(|| {
            let module = shader(device, "near", NEAR);
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("near"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
            let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
            (pipeline, device.create_buffer(&wgpu::BufferDescriptor { label: Some("near size"), size: 16, usage, mapped_at_creation: false }))
        });
        self.queue.write_buffer(size, 0, bytemuck::cast_slice(&[b[0] as u32, b[1] as u32, b[2] as u32, 0]));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("near"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: size.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.pool.as_ref().unwrap().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.brick_tex.as_ref().unwrap().create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 3, resource: self.near.as_entire_binding() },
            ],
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            let [x, y, z] = b.map(|v| (v as u32).div_ceil(4));
            pass.dispatch_workgroups(x, y, z);
        }
        self.queue.submit([enc.finish()]);
    }

    fn make_env_texture(device: &wgpu::Device, queue: &wgpu::Queue, w: u32, h: u32, data: &[u16]) -> wgpu::Texture {
        let t = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("environment"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            t.as_image_copy(),
            bytemuck::cast_slice(data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        t
    }

    /// Upload `data` (u32 per brick) into a sub-box of the brick map texture.
    fn write_map(&self, tex: &wgpu::Texture, origin: [usize; 3], size: [usize; 3], data: &[u32]) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d { x: origin[0] as u32, y: origin[1] as u32, z: origin[2] as u32 },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] as u32 * 4), rows_per_image: Some(size[1] as u32) },
            wgpu::Extent3d { width: size[0] as u32, height: size[1] as u32, depth_or_array_layers: size[2] as u32 },
        );
    }

    /// Whether the GPU's pool can hold the grid as it is: room for its bricks, and for their
    /// flags just when it has any.
    fn pool_fits(&self, grid: &Grid) -> bool {
        self.pool.is_some() && self.pool_room >= (grid.slots() * 512) as u64 && self.flagged == grid.flags.is_some()
    }

    /// Make the GPU brick pool big enough for the grid (reallocating with room to grow) and
    /// upload either everything or just the given slots.
    fn upload_pool(&mut self, grid: &Grid, all: bool, slots: &[usize]) {
        let need = (grid.slots().max(1) * 512) as u64;
        let mut all = all;
        if !self.pool_fits(grid) || self.pool_room < need {
            let size = (need * 3 / 2).max(1 << 20).div_ceil(512) * 512;
            self.flagged = grid.flags.is_some();
            self.pool_room = size;
            self.pool = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("voxel bricks"),
                size: if self.flagged { size + size / 4 } else { size },
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            all = true;
        }
        let pool = self.pool.as_ref().unwrap();
        if all {
            if !grid.pool.is_empty() {
                self.queue.write_buffer(pool, 0, &grid.pool);
                if let Some(f) = &grid.flags {
                    self.queue.write_buffer(pool, self.pool_room, bytemuck::cast_slice(f));
                }
            }
            return;
        }
        for &slot in slots {
            self.queue.write_buffer(pool, (slot * 512) as u64, &grid.pool[slot * 512..(slot + 1) * 512]);
            if let Some(f) = &grid.flags {
                self.queue.write_buffer(pool, self.pool_room + (slot * 128) as u64, bytemuck::cast_slice(&f[slot * 32..(slot + 1) * 32]));
            }
        }
    }

    pub fn set_scene(&mut self, grid: &Grid, materials: &[f32]) -> Result<(), String> {
        let max = self.device.limits().max_texture_dimension_3d as usize;
        if grid.bdims.iter().any(|&n| n > max) {
            return Err(format!("scene is {:?} voxels; this GPU allows {} per axis", grid.dims, max * 8));
        }
        let [bx, by, bz] = grid.bdims;
        let bt = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("brick map"),
            size: wgpu::Extent3d { width: bx as u32, height: by as u32, depth_or_array_layers: bz as u32 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::R32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.write_map(&bt, [0; 3], grid.bdims, &grid.map);
        self.brick_tex = Some(bt);
        self.upload_pool(grid, true, &[]);
        self.near_stale = true;
        self.changes += 1;
        self.objects_stale = true;
        self.grid_origin = grid.origin;
        self.grid_dims = grid.dims;
        self.queue.write_buffer(&self.materials, 0, bytemuck::cast_slice(materials));
        self.material_table = materials.to_vec();
        self.upload_see_through();
        self.update_lamps(grid);
        self.samples = 0;
        Ok(())
    }

    /// New material table (after a palette edit).
    pub fn set_materials(&mut self, grid: &Grid, materials: &[f32]) {
        self.queue.write_buffer(&self.materials, 0, bytemuck::cast_slice(materials));
        self.material_table = materials.to_vec();
        self.upload_see_through();
        self.update_lamps(grid);
        self.changes += 1;
        self.samples = 0;
    }

    /// Which materials are see-through, for the shaped voxels.
    fn upload_see_through(&self) {
        self.queue.write_buffer(&self.shape_table, 0, bytemuck::cast_slice(&crate::shape_table::see_through(&self.material_table)));
    }

    /// New lights (lights::pack); starts the render over if they changed.
    pub fn set_lights(&mut self, grid: &Grid, lights: Vec<f32>) {
        if lights != self.lights {
            self.lights = lights;
            self.update_lamps(grid);
            self.samples = 0;
        }
    }

    fn update_lamps(&mut self, grid: &Grid) {
        if self.material_table.len() < 256 * 16 {
            return;
        }
        self.lamp_cells = grid.lamp_cells(&self.material_table);
        self.upload_lamps();
    }

    /// The lamp list for the grid's lamps at or above the cut, and the lights, to the GPU.
    fn upload_lamps(&mut self) {
        if self.material_table.len() < 256 * 16 {
            return;
        }
        let mut data = crate::scene::lamp_list(&self.lamp_cells.0, &self.lamp_cells.1, self.cut);
        if !self.lights.is_empty() {
            data[3] = (data.len() / 4) as f32;
            data.extend_from_slice(&self.lights);
        }
        let bytes: &[u8] = bytemuck::cast_slice(&data);
        if self.lamps.size() < bytes.len() as u64 {
            self.lamps = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lamps"),
                size: (bytes.len() as u64 * 3 / 2).div_ceil(16) * 16,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue.write_buffer(&self.lamps, 0, bytes);
    }

    /// Re-upload only the bricks inside the changed regions of the grid passed to set_scene.
    pub fn update_regions(&mut self, grid: &Grid, boxes: &[GridBox]) {
        if self.brick_tex.is_none() || boxes.is_empty() {
            return;
        }
        let grew = !self.pool_fits(grid);
        if grew {
            self.upload_pool(grid, true, &[]);
        }
        let [bx, by, _] = grid.bdims;
        let mut slots = vec![];
        for b in boxes {
            let lo = b.min.map(|v| v >> 3);
            let hi = [0, 1, 2].map(|i| (b.max[i] >> 3).min(grid.bdims[i] - 1));
            let bs = [0, 1, 2].map(|i| hi[i] - lo[i] + 1);
            let mut sub = vec![0u32; bs[0] * bs[1] * bs[2]];
            for k in 0..bs[2] {
                for j in 0..bs[1] {
                    let src = lo[0] + bx * (lo[1] + j + by * (lo[2] + k));
                    let row = &grid.map[src..src + bs[0]];
                    sub[bs[0] * (j + bs[1] * k)..][..bs[0]].copy_from_slice(row);
                    slots.extend(row.iter().filter(|&&m| m != 0).map(|&m| m as usize - 1));
                }
            }
            self.write_map(self.brick_tex.as_ref().unwrap(), lo, bs, &sub);
        }
        // Many changed bricks: one upload of the whole pool beats thousands of small ones.
        if !grew {
            let all = slots.len() * 4 > grid.slots();
            self.upload_pool(grid, all, &slots);
        }
        self.near_stale = true;
        self.changes += 1;
        self.objects_stale = true;
        self.update_lamps(grid);
        self.samples = 0;
    }

    pub fn set_environment(&mut self, env: &Environment) {
        self.env_tex = Self::make_env_texture(&self.device, &self.queue, env.width, env.height, &env.data);
        self.env_table = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("env table"),
            contents: bytemuck::cast_slice(&env.table),
            usage: wgpu::BufferUsages::STORAGE,
        });
        self.env_sample = [env.sample_w, env.sample_h];
        self.samples = 0;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == self.width && height == self.height && self.accum.is_some() {
            return;
        }
        self.width = width;
        self.height = height;
        self.accum = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("accum"),
            size: width as u64 * height as u64 * 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        }));
        let px = width as u64 * height as u64;
        let buffer = |label: &str, size: u64| {
            Some(self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false }))
        };
        self.feat = buffer("denoise guides", px * 32);
        self.ping_a = buffer("denoise a", px * 16);
        self.ping_b = buffer("denoise b", px * 16);
        let (bw, bh) = (width.div_ceil(4).max(1), height.div_ceil(4).max(1));
        let tex = |label: &str, w: u32, h: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let bloom_usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        self.bloom_a = Some(tex("bloom a", bw, bh, wgpu::TextureFormat::Rgba16Float, bloom_usage));
        self.bloom_b = Some(tex("bloom b", bw, bh, wgpu::TextureFormat::Rgba16Float, bloom_usage));
        self.bloom_c = Some(tex("bloom c", bw, bh, wgpu::TextureFormat::Rgba16Float, bloom_usage));
        self.bloom_d = Some(tex("bloom d", bw, bh, wgpu::TextureFormat::Rgba16Float, bloom_usage));
        self.bloom_e = Some(tex("bloom e", bw, bh, wgpu::TextureFormat::Rgba16Float, bloom_usage));
        self.target = Some(output_texture(&self.device, "output", width, height));
        if let Some(l) = &mut self.look {
            l.resized();
        }
        self.samples = 0;
    }

    /// `cut`: the grid z below which the tracer leaves voxels out (0 for none; see `ground_cut`).
    pub(crate) fn params_bytes(&self, f: &Frame, size: [u32; 2], cut: u32) -> Vec<u8> {
        let c = &f.camera.traced();
        let l = &f.lighting;
        let mut fv = [0f32; 112];
        let put = |fv: &mut [f32; 112], slot: usize, v: [f64; 3], w: f64| {
            fv[slot * 4..slot * 4 + 4].copy_from_slice(&[v[0] as f32, v[1] as f32, v[2] as f32, w as f32]);
        };
        fv[84..88].copy_from_slice(&[f.shape.mode as f32, f.shape.radius as f32, f.grid.map_or(0.0, |g| g.width as f32), 0.0]);
        if let Some(g) = &f.grid {
            put(&mut fv, 27, g.color, g.spacing as f64);
        }
        fv[88..92].copy_from_slice(&[c.blades as f32, c.blade_rotation.to_radians() as f32, if c.panorama { 1.0 } else { 0.0 }, f.sampling.clamp as f32]);
        if let Some(e) = f.camera_close.as_ref().map(|e| e.traced()) {
            put(&mut fv, 23, e.position, e.aperture);
            put(&mut fv, 24, e.forward, e.focus_distance);
            put(&mut fv, 25, e.right, e.scale);
            put(&mut fv, 26, e.up, 1.0);
        }
        put(&mut fv, 0, c.position, c.aperture);
        put(&mut fv, 1, c.forward, c.focus_distance);
        put(&mut fv, 2, c.right, c.scale);
        put(&mut fv, 3, c.up, if c.orthographic { 1.0 } else { 0.0 });
        put(&mut fv, 4, l.sun_direction, l.sun_cos_radius);
        put(&mut fv, 5, l.sun_color, if l.sun_enabled { 1.0 } else { 0.0 });
        put(&mut fv, 7, l.background.unwrap_or([0.0; 3]), if l.background.is_some() { 1.0 } else { 0.0 });
        put(&mut fv, 8, l.ground.unwrap_or([0.0; 3]), if l.ground.is_some() { 1.0 } else { 0.0 });
        put(&mut fv, 9, self.grid_origin.map(|v| v as f64), l.ground_height);
        put(&mut fv, 12, l.rayleigh, l.mie_density);
        put(&mut fv, 13, l.mie_color, l.mie_g);
        // HDR mode without an image falls back to the atmosphere.
        let mode = if l.sky_mode == 2 && self.env_sample[0] == 0 { 1 } else { l.sky_mode };
        fv[56..60].copy_from_slice(&[mode as f32, l.hdr_intensity as f32, l.hdr_rotation as f32, l.mie_extinction as f32]);
        // Slot 6 is the uniform sky's radiance, or with the atmosphere the sun that lights it.
        put(&mut fv, 6, if mode == 1 { l.atmosphere_sun } else { l.sky_color }, 0.0);
        let radius = (self.grid_dims[0] as f64).hypot(self.grid_dims[1] as f64) / 2.0;
        fv[60..64].copy_from_slice(&[radius as f32, l.horizon_fade as f32, if l.sun_disk { 1.0 } else { 0.0 }, l.fog_g as f32]);
        put(&mut fv, 17, l.fog_color, l.fog_density);
        let sm = &f.sampling;
        fv[72..76].copy_from_slice(&[sm.diffuse as f32, sm.specular as f32, sm.scatter as f32, sm.energy as f32]);
        fv[80..84].copy_from_slice(&[l.display.0 as f32, l.display.1 as f32, 0.0, 0.0]);
        let mut bytes: Vec<u8> = bytemuck::cast_slice(&fv).to_vec();
        let u = |bytes: &mut Vec<u8>, at: usize, vals: [u32; 4]| bytes[at * 4..at * 4 + 16].copy_from_slice(bytemuck::cast_slice(&vals));
        let d = self.grid_dims;
        u(&mut bytes, 40, [d[0] as u32, d[1] as u32, d[2] as u32, self.samples]);
        u(&mut bytes, 44, [size[0], size[1], f.max_bounces, 1]);
        u(&mut bytes, 64, [self.env_sample[0], self.env_sample[1], if self.env_sample[0] > 0 { 1 } else { 0 }, 0]);
        let flags_at = if self.flagged { (self.pool_room / 4) as u32 } else { 0 };
        u(&mut bytes, 76, [sm.flags, cut, flags_at, 0]);
        bytes
    }

    fn trace_group(&self, pipeline: &wgpu::ComputePipeline) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trace"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.pool.as_ref().unwrap().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.brick_tex.as_ref().unwrap().create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 3, resource: self.materials.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: self.accum.as_ref().unwrap().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.env_tex.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 6, resource: self.env_table.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: self.feat.as_ref().unwrap().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 9, resource: self.lamps.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 11, resource: self.shape_table.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 12, resource: self.near.as_entire_binding() },
            ],
        })
    }

    /// Trace `count` samples per pixel. Each sample is its own submission so its uniforms land in order.
    pub fn trace(&mut self, frame: &Frame, count: u32) {
        // With the ground on, nothing below it is rendered: no voxel, shadow, light or medium.
        let cut = ground_cut(&frame.lighting, self.grid_origin[2], self.grid_dims[2]);
        if cut != self.cut {
            self.cut = cut;
            self.upload_lamps();
            self.samples = 0;
        }
        let shape = frame.shape.mode;
        self.set_matte(if frame.matte.alpha { 1 + frame.matte.shadow_catcher as u32 } else { 0 });
        let variant = (shape, self.matte, self.flagged, frame.grid.is_some());
        if !self.trace.contains_key(&variant) {
            self.trace.insert(variant, trace_pipeline(&self.device, &self.trace_module, variant));
        }
        if crate::settings::NEAR_SHAPES.contains(&crate::settings::SHAPES[shape]) {
            self.update_near();
        }
        let pipeline = &self.trace[&variant];
        let group = self.trace_group(pipeline);
        for _ in 0..count {
            self.queue.write_buffer(&self.params, 0, &self.params_bytes(frame, [self.width, self.height], cut));
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(self.width.div_ceil(8), self.height.div_ceil(8), 1);
            }
            self.queue.submit([enc.finish()]);
            self.samples += 1;
        }
    }

    /// The kind of background being traced: the guides' buffer has the shadow catcher's sums
    /// after them, as big again.
    fn set_matte(&mut self, matte: u32) {
        let px = self.width as u64 * self.height as u64;
        let limits = self.device.limits();
        // A picture so big that this GPU has no room for the catcher's sums keeps its ground.
        let room = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        let matte = if matte == 2 && px * 64 > room { 1 } else { matte };
        if matte != self.matte {
            self.matte = matte;
            self.samples = 0;
        }
        let storage = |label: &str, size: u64| self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let guides = px * if matte == 2 { 64 } else { 32 };
        if self.feat.as_ref().is_some_and(|f| f.size() != guides) {
            self.feat = Some(storage("denoise guides", guides));
            self.samples = 0;
        }
        if matte == 0 {
            self.shadow = None;
            return;
        }
        let size = if matte == 2 { px * 16 } else { 16 };
        if self.shadow.as_ref().is_none_or(|s| s[0].size() != size) {
            self.shadow = Some([storage("shadow a", size), storage("shadow b", size)]);
        }
        if self.alpha.is_none() {
            self.alpha = Some(self.alpha_passes());
        }
    }

    fn alpha_passes(&self) -> AlphaPasses {
        let device = &self.device;
        let module = shader(device, "present alpha", PRESENT_ALPHA);
        let present = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present alpha"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())] }),
            multiview_mask: None,
            cache: None,
        });
        let dn = shader(device, "denoise", DENOISE);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("denoise"), bind_group_layouts: &[Some(&self.dn_layout)], ..Default::default() });
        let pipe = |entry: &str, matte: u32| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &dn,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions { constants: &[("MATTE", matte as f64)], ..Default::default() },
                cache: None,
            })
        };
        let post = device.create_buffer(&wgpu::BufferDescriptor { label: Some("post alpha"), size: 48, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        AlphaPasses { present, post, denoise: [("prep", 1), ("shadowPrep", 2)].map(|(first, m)| [pipe(first, m), pipe("atrous", m), pipe("finish", m)]) }
    }

    /// Denoise the current average into ping_a (same passes as renderer.ts).
    fn encode_denoise(&self, enc: &mut wgpu::CommandEncoder, strength: f64) {
        let (a, b) = (self.ping_a.as_ref().unwrap(), self.ping_b.as_ref().unwrap());
        match (&self.alpha, self.matte) {
            (Some(p), 1 | 2) => self.encode_denoise_with(enc, strength, &p.denoise[0], DENOISE_PASSES, a, b),
            _ => self.encode_denoise_with(enc, strength, &[&self.dn_prep, &self.dn_atrous, &self.dn_finish], DENOISE_PASSES, a, b),
        }
    }

    /// The denoiser's passes with the given pipelines, `n` (odd) of them the repeated one, into `a`
    /// (`b` is for in between). With `n` 0 the first and last alone, from `b` into `a`.
    fn encode_denoise_with<P: std::borrow::Borrow<wgpu::ComputePipeline>>(&self, enc: &mut wgpu::CommandEncoder, strength: f64, pipes: &[P; 3], n: usize, a: &wgpu::Buffer, b: &wgpu::Buffer) {
        for u in 0..DENOISE_PASSES + 2 {
            let step = if u >= 1 && u <= DENOISE_PASSES { (1u32 << (u - 1)) as f32 } else { 1.0 };
            let mut buf = [0u8; 32];
            buf[0..8].copy_from_slice(bytemuck::cast_slice(&[self.width, self.height]));
            buf[8..20].copy_from_slice(bytemuck::cast_slice(&[self.samples.max(1) as f32, step, strength as f32]));
            self.queue.write_buffer(&self.dn_uniforms[u], 0, &buf);
        }
        let group = |u: usize, src: &wgpu::Buffer, dst: &wgpu::Buffer| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("denoise"),
                layout: &self.dn_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.dn_uniforms[u].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: self.accum.as_ref().unwrap().as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.feat.as_ref().unwrap().as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: src.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: dst.as_entire_binding() },
                ],
            })
        };
        let (mut from, mut to) = if n == 0 { (b, a) } else { (a, b) };
        let mut groups = vec![group(0, to, from)];
        for k in 0..n {
            groups.push(group(k + 1, from, to));
            std::mem::swap(&mut from, &mut to);
        }
        groups.push(group(n + 1, from, to));
        assert!(std::ptr::eq(to, a), "denoised result must land in a");
        let wg = (self.width.div_ceil(8), self.height.div_ceil(8));
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(pipes[0].borrow());
        pass.set_bind_group(0, &groups[0], &[]);
        pass.dispatch_workgroups(wg.0, wg.1, 1);
        pass.set_pipeline(pipes[1].borrow());
        for g in &groups[1..=n] {
            pass.set_bind_group(0, g, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
        }
        pass.set_pipeline(pipes[2].borrow());
        pass.set_bind_group(0, &groups[n + 1], &[]);
        pass.dispatch_workgroups(wg.0, wg.1, 1);
    }

    /// Bloom (see bloom.wgsl.ts): threshold to quarter resolution in `a`, then for each level
    /// blur `a` a little wider (across into `b`, down back into `a`) and add it to the sum, which
    /// ping-pongs between `c` and `d` and ends in `d`. Wide levels are blurred down into `e`
    /// instead, leaving `a` as their shared source (see `bloom_steps`).
    fn encode_bloom(&self, enc: &mut wgpu::CommandEncoder, p: &Post, source: &wgpu::Buffer, samples: f32) {
        let (a, b) = (self.bloom_a.as_ref().unwrap(), self.bloom_b.as_ref().unwrap());
        let (c, d) = (self.bloom_c.as_ref().unwrap(), self.bloom_d.as_ref().unwrap());
        let e = self.bloom_e.as_ref().unwrap();
        let (bw, bh) = (a.width(), a.height());
        let write = |i: usize, radius: f64, dir: [f32; 2]| {
            let mut buf = [0u8; 48];
            buf[0..16].copy_from_slice(bytemuck::cast_slice(&[self.width, self.height, bw, bh]));
            buf[16..40].copy_from_slice(bytemuck::cast_slice(&[samples, p.exposure as f32, p.bloom_threshold as f32, radius as f32, dir[0], dir[1]]));
            self.queue.write_buffer(&self.bloom_uniforms[i], 0, &buf);
        };
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        write(0, 0.0, [0.0, 0.0]);
        let prep = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bloom_prep.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.bloom_uniforms[0].as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: source.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view(a)) },
            ],
        });
        let blur = |u: &wgpu::Buffer, dst: &wgpu::Texture, src: &wgpu::Texture| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.bloom_blur.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view(dst)) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view(src)) },
                ],
            })
        };
        let add = |u: &wgpu::Buffer, dst: &wgpu::Texture, prev: &wgpu::Texture, from: &wgpu::Texture| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.bloom_acc.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view(dst)) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view(from)) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&view(prev)) },
                ],
            })
        };
        let mut groups = vec![];
        let weights = bloom_weights(p.bloom_scale);
        for (k, (sx, sy, hold)) in bloom_steps(p.bloom_aspect, bw, bh).into_iter().enumerate() {
            let (rx, sxs) = stride(sx);
            let (ry, sys) = stride(sy);
            let u = 1 + 3 * k;
            write(u, rx, [sxs, 0.0]);
            write(u + 1, ry, [0.0, sys]);
            // The first level starts the sum (negative weight); the last one ends in d.
            let w = weights[k];
            write(u + 2, if k == 0 { -w } else { w }, [0.0, 0.0]);
            let (dst, prev) = if (BLOOM_LEVELS - 1 - k).is_multiple_of(2) { (d, c) } else { (c, d) };
            let out = if hold { e } else { a };
            groups.push((blur(&self.bloom_uniforms[u], b, a), blur(&self.bloom_uniforms[u + 1], out, b), add(&self.bloom_uniforms[u + 2], dst, prev, out)));
        }
        let mut pass = enc.begin_compute_pass(&Default::default());
        let wg = (bw.div_ceil(8), bh.div_ceil(8));
        pass.set_pipeline(&self.bloom_prep);
        pass.set_bind_group(0, &prep, &[]);
        pass.dispatch_workgroups(wg.0, wg.1, 1);
        for (h, v, acc) in &groups {
            pass.set_pipeline(&self.bloom_blur);
            pass.set_bind_group(0, h, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            pass.set_bind_group(0, v, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            pass.set_pipeline(&self.bloom_acc);
            pass.set_bind_group(0, acc, &[]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
        }
    }

    /// Tone-map the current average into the output texture (see `output_view`). A transparent
    /// background is drawn as a checkerboard.
    pub fn present(&mut self, p: &Post) {
        self.prepare_look(p);
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.encode_present(&mut enc, p, true);
        self.queue.submit([enc.finish()]);
    }

    fn encode_present(&self, enc: &mut wgpu::CommandEncoder, p: &Post, on_screen: bool) {
        let target = self.target.as_ref().unwrap();
        // With looks on (look.rs), light passes through encode_tone on its way to bloom, and what
        // is made here is the picture encode_finish carries on from.
        let unfinished = self.unfinished(p);
        let denoise = p.denoise > 0.0 && self.samples > 0;
        if denoise {
            self.encode_denoise(enc, p.denoise);
        }
        // The denoised image is already an average; the raw one is a sum of samples.
        let (source, samples) = if denoise { (self.ping_a.as_ref().unwrap(), 1.0) } else { (self.accum.as_ref().unwrap(), self.samples.max(1) as f32) };
        let (source, samples) = self.encode_tone(enc, p, source, samples).map_or((source, samples), |toned| (toned, 1.0));
        if p.bloom_mix > 0.0 {
            self.encode_bloom(enc, p, source, samples);
        }
        let mut buf = [0u8; 32];
        buf[0..8].copy_from_slice(bytemuck::cast_slice(&[self.width, self.height]));
        buf[8..16].copy_from_slice(bytemuck::cast_slice(&[samples, p.exposure as f32]));
        buf[16..20].copy_from_slice(bytemuck::bytes_of(&p.tonemap));
        buf[20..32].copy_from_slice(bytemuck::cast_slice(&[p.gamma as f32, p.vignette as f32, p.bloom_mix as f32]));
        let alpha = self.alpha.as_ref().filter(|_| self.matte > 0).zip(self.shadow.as_ref());
        let (pipeline, uniform) = alpha.map_or((&self.present, &self.post), |(a, _)| (&a.present, &a.post));
        let half = if alpha.is_some() { &self.present_alpha_half } else { &self.present_half };
        let pipeline = unfinished.and(half.as_ref()).unwrap_or(pipeline);
        let checker = if on_screen && alpha.is_some() { (self.width.min(self.height) as f32 / 40.0).round().max(4.0) } else { 0.0 };
        self.queue.write_buffer(uniform, 0, &buf);
        let bloom = self.bloom_d.as_ref().unwrap().create_view(&Default::default());
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: source.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&bloom) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
        ];
        if let Some((a, shadow)) = alpha {
            if self.matte == 2 {
                // The shadow catcher's image is worked out from its sums, denoised or not.
                self.encode_denoise_with(enc, p.denoise.max(0.0), &a.denoise[1], if denoise { DENOISE_PASSES } else { 0 }, &shadow[0], &shadow[1]);
            }
            // (Behind the finished picture: after the looks, if there are any.)
            let now: f32 = if unfinished.is_none() { checker } else { 0.0 };
            self.queue.write_buffer(uniform, 32, bytemuck::cast_slice(&[now.to_bits(), (self.matte == 2) as u32, 0, 0]));
            entries.push(wgpu::BindGroupEntry { binding: 4, resource: shadow[0].as_entire_binding() });
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("present"), layout: &pipeline.get_bind_group_layout(0), entries: &entries });
        let view = unfinished.unwrap_or(target).create_view(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        if unfinished.is_some() {
            self.encode_finish(enc, p, target, checker);
        }
    }

    /// Tone-map the current average and read it back as RGBA8 rows. With a transparent background
    /// the alpha is straight (the colour isn't multiplied by it); otherwise it is 255.
    pub fn read_pixels(&mut self, p: &Post) -> Vec<u8> {
        self.prepare_look(p);
        let target = self.target.as_ref().unwrap();
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.encode_present(&mut enc, p, false);
        self.read_texture(enc, target, self.width, self.height)
    }

    /// `read_pixels` as the Render view shows it: a transparent background is a checkerboard.
    pub fn read_shown(&mut self, p: &Post) -> Vec<u8> {
        self.prepare_look(p);
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.encode_present(&mut enc, p, true);
        self.read_texture(enc, self.target.as_ref().unwrap(), self.width, self.height)
    }

    /// The Model view as last drawn, as (width, height, RGBA8 rows), fully opaque.
    pub fn read_model_pixels(&self) -> Option<(u32, u32, Vec<u8>)> {
        let target = self.model_target.as_ref()?;
        let enc = self.device.create_command_encoder(&Default::default());
        let mut px = self.read_texture(enc, target, self.model_width, self.model_height);
        for a in px.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
        Some((self.model_width, self.model_height, px))
    }

    /// One more sample per pixel of the render passes (passes.wgsl), the picture's sample number
    /// `sample`; `first` starts the sums over. `found` gets the pixels whose ray met something:
    /// the pixel, the grid cell and its palette index (256: the ground).
    pub fn trace_pass(&mut self, frame: &Frame, sample: u32, first: bool, found: Option<&mut dyn FnMut(usize, [u32; 3], u32)>) {
        let px = self.width as u64 * self.height as u64;
        if self.pass_buffers.as_ref().is_none_or(|b| b[1].size() != px * 8) {
            self.pass_buffers = Some([32, 8].map(|n| {
                self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("passes"), size: px * n, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false })
            }));
        }
        let shape = frame.shape.mode;
        if crate::settings::NEAR_SHAPES.contains(&crate::settings::SHAPES[shape]) {
            self.update_near();
        }
        let key = (shape, self.flagged);
        if !self.pass_pipelines.contains_key(&key) {
            let module = self.pass_module.get_or_insert_with(|| shader(&self.device, "passes", &passes_wgsl()));
            let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("passes"),
                layout: None,
                module,
                entry_point: Some("passes"),
                compilation_options: wgpu::PipelineCompilationOptions { constants: &[("SHAPE", shape as f64), ("OBJECT_FLAGS", self.flagged as u32 as f64)], ..Default::default() },
                cache: None,
            });
            self.pass_pipelines.insert(key, pipeline);
        }
        let pipeline = &self.pass_pipelines[&key];
        let cut = ground_cut(&frame.lighting, self.grid_origin[2], self.grid_dims[2]);
        let mut bytes = self.params_bytes(frame, [self.width, self.height], cut);
        bytes[43 * 4..44 * 4].copy_from_slice(&sample.to_ne_bytes());
        bytes[79 * 4..80 * 4].copy_from_slice(&(first as u32 | ((frame.matte.shadow_catcher as u32) << 1)).to_ne_bytes());
        self.queue.write_buffer(&self.params, 0, &bytes);
        let [sums, hits] = self.pass_buffers.as_ref().unwrap();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("passes"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.pool.as_ref().unwrap().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.brick_tex.as_ref().unwrap().create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 3, resource: self.materials.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 11, resource: self.shape_table.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 12, resource: self.near.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 13, resource: sums.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 14, resource: hits.as_entire_binding() },
            ],
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(self.width.div_ceil(8), self.height.div_ceil(8), 1);
        }
        let Some(found) = found else {
            self.queue.submit([enc.finish()]);
            return self.wait();
        };
        self.read_buffer(enc, hits, |words| {
            for (i, h) in words.chunks_exact(8).enumerate() {
                let [a, b] = [0, 4].map(|k| u32::from_ne_bytes(h[k..k + 4].try_into().unwrap()));
                if b >> 16 != 0xFFFF {
                    found(i, [a & 0xFFFF, a >> 16, b & 0xFFFF], b >> 16);
                }
            }
        });
    }

    /// The render passes' sums so far, two per pixel (see PassSums).
    pub fn read_passes(&self) -> PassSums {
        let mut out = vec![];
        if let Some([sums, _]) = &self.pass_buffers {
            self.read_buffer(self.device.create_command_encoder(&Default::default()), sums, |b| out = bytemuck::pod_collect_to_vec(b));
        }
        out
    }

    /// Run `enc`, then hand over the contents of `buffer`.
    fn read_buffer(&self, mut enc: wgpu::CommandEncoder, buffer: &wgpu::Buffer, take: impl FnOnce(&[u8])) {
        let size = buffer.size();
        let read = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("readback"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        enc.copy_buffer_to_buffer(buffer, 0, &read, 0, size);
        self.queue.submit([enc.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map readback"));
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("GPU poll");
        take(&read.slice(..).get_mapped_range().expect("map readback"));
    }

    /// Run `enc`, then copy `texture` (RGBA8, width × height) back as tightly packed rows.
    fn read_texture(&self, mut enc: wgpu::CommandEncoder, texture: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
        let row = (width * 4).div_ceil(256) * 256;
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &read, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) } },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map readback"));
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("GPU poll");
        let data = read.slice(..).get_mapped_range().expect("map readback");
        let mut out = vec![0u8; (width * height * 4) as usize];
        for y in 0..height as usize {
            let w = width as usize * 4;
            out[y * w..(y + 1) * w].copy_from_slice(&data[y * row as usize..y * row as usize + w]);
        }
        out
    }

    /// A number that goes up whenever the voxels, their materials or their objects change.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The rendered image for the UI to draw (None before the first resize). The present pass
    /// has already gamma-encoded it, and egui writes texture values to the screen as they are,
    /// so this is a plain (not sRGB) view: an sRGB view would decode the gamma a second time and
    /// darken everything.
    pub fn output_view(&self) -> Option<wgpu::TextureView> {
        self.target.as_ref().map(|t| t.create_view(&Default::default()))
    }

    /// The Model view image for the UI to draw (see output_view).
    pub fn model_view(&self) -> Option<wgpu::TextureView> {
        self.model_target.as_ref().map(|t| t.create_view(&Default::default()))
    }

    pub fn resize_model(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if width == self.model_width && height == self.model_height && self.preview_buf.is_some() {
            return;
        }
        self.model_width = width;
        self.model_height = height;
        self.preview_buf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model view"),
            size: width as u64 * height as u64 * 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        }));
        self.model_target = Some(output_texture(&self.device, "model view output", width, height));
    }

    /// Draw the Model view (flat shading, edges, ground grid). `focus` dims everything
    /// outside a world-voxel box (the open group or the model being edited).
    /// The voxels to show as selected in the Model view (world cells).
    pub fn set_selection(&mut self, cells: &[[i32; 3]]) {
        self.sel_block = cell_block(cells);
        self.upload_selection();
    }

    /// The voxels of the model being edited (world cells), or none: other objects inside the
    /// focus box are then dimmed too, so only the model's own voxels look editable.
    pub fn set_focus_cells(&mut self, cells: Option<&[[i32; 3]]>) {
        self.focus_block = cells.map(cell_block).unwrap_or_default();
        self.upload_selection();
    }

    fn upload_selection(&mut self) {
        let mut words = self.sel_block.clone();
        if !self.focus_block.is_empty() {
            words[6] = words.len() as u32;
            words.extend_from_slice(&self.focus_block);
        }
        let bytes: &[u8] = bytemuck::cast_slice(&words);
        if bytes.len() as u64 > self.selection.size() {
            self.selection = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("selection"), size: (bytes.len() as u64).next_power_of_two(), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        }
        self.queue.write_buffer(&self.selection, 0, bytes);
    }

    /// Draw the Model view. `hide`: what to leave out (bits: 1 grid, 2 ground, 4 voxel edges), and
    /// 8 sun shadows on, 16 only the edited model (Background off; see preview.wgsl).
    pub fn draw_model(&mut self, frame: &Frame, focus: Option<([f32; 3], [f32; 3])>, hide: u32) {
        if self.brick_tex.is_none() || self.accum.is_none() {
            return;
        }
        if self.preview_buf.is_none() {
            self.resize_model(self.width.max(1), self.height.max(1));
        }
        let (w, h) = (self.model_width, self.model_height);
        // The Model view draws everything, below the ground too.
        self.queue.write_buffer(&self.preview_params, 0, &self.params_bytes(frame, [w, h], 0));
        let mut f = [0f32; 8];
        if let Some((lo, hi)) = focus {
            f[..3].copy_from_slice(&lo);
            f[4..7].copy_from_slice(&hi);
            f[7] = 1.0;
        }
        f[3] = hide as f32;
        self.queue.write_buffer(&self.focus, 0, bytemuck::cast_slice(&f));
        let buf = self.preview_buf.as_ref().unwrap();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("preview"),
            layout: &self.preview.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.preview_params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.pool.as_ref().unwrap().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.brick_tex.as_ref().unwrap().create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 3, resource: self.materials.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 8, resource: self.focus.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 10, resource: self.selection.as_entire_binding() },
            ],
        });
        // Present it as-is: one "sample", no tone mapping, gamma 2.2.
        let mut post = [0u8; 32];
        post[0..8].copy_from_slice(bytemuck::cast_slice(&[w, h]));
        post[8..16].copy_from_slice(bytemuck::cast_slice(&[1f32, 1.0]));
        post[20..32].copy_from_slice(bytemuck::cast_slice(&[2.2f32, 0.0, 0.0]));
        self.queue.write_buffer(&self.post, 0, &post);
        let present = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present model"),
            layout: &self.present.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.post.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.bloom_d.as_ref().unwrap().create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.preview);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
        let view = self.model_target.as_ref().unwrap().create_view(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present model"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.present);
            pass.set_bind_group(0, &present, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
    }

    /// Block until queued GPU work is done (keeps progress reporting honest).
    pub fn wait(&self) {
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
    }
}

/// The grid z below which the path tracer leaves every voxel out (`flags.y` in pathtrace.wgsl):
/// with the ground on, the ground's height in the grid (cells wholly below the plane go; a cell
/// the plane cuts through stays), 0 to `dims_z`; with the ground off, 0 (nothing is left out).
/// A scene whose ground is its lowest voxel (no `ground.height` setting) gets 0: unchanged.
pub fn ground_cut(l: &crate::settings::Lighting, origin_z: i32, dims_z: usize) -> u32 {
    if l.ground.is_none() || !l.ground_height.is_finite() {
        return 0;
    }
    (l.ground_height - origin_z as f64).floor().clamp(0.0, dims_z as f64) as u32
}

/// An RGBA8 texture the present pass draws into; it can be read back, or viewed as sRGB by the UI.
fn output_texture(device: &wgpu::Device, label: &str, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    encode_png_as(width, height, rgba, png::ColorType::Rgba, png::BitDepth::Eight)
}

/// A PNG of any kind of pixel (16-bit ones high byte first).
pub fn encode_png_as(width: u32, height: u32, data: &[u8], colour: png::ColorType, depth: png::BitDepth) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(colour);
        enc.set_depth(depth);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(data).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Bloom, fitted in scene light (before the tone curve) against MagicaVoxel's renders of
/// lamp-test.vox at Mix 25-100, Size 1-100 and Aspect 0-100 (test-scenes/reference/bloom/; within
/// about 9% of its glow everywhere it can be measured). The glow is the light above the
/// threshold spread by a fixed kernel: nine Gaussians whose sigma doubles from 0.21% of the image
/// height, in the amounts below. Mix scales the whole glow, Size adds a tighter halo on top of
/// the base one (it doesn't widen anything) and Aspect stretches every blur across.
/// Mirrors renderer.ts.
const BLOOM_LEVELS: usize = 9;
/// Sigma of the first level, as a fraction of the image height.
const BLOOM_SIGMA: f64 = 2.0 / 960.0;
/// Share of the light above the threshold each level spreads at Mix 1: the base glow (about even
/// per octave, so it falls off as 1 / distance², with a tight core)...
const BLOOM_BASE: [f64; BLOOM_LEVELS] = [0.042, 0.0261, 0.0064, 0.0102, 0.0089, 0.0098, 0.0095, 0.0099, 0.016];
/// ...and what Size 100 (_scale 1) adds: a halo that halves per octave.
const BLOOM_HALO: [f64; BLOOM_LEVELS] = [0.0, 0.0, 0.112, 0.0308, 0.021, 0.0113, 0.0044, 0.0039, 0.001];
/// Aspect 100 makes every blur this many times wider than tall (Aspect 50: its square root).
const BLOOM_STRETCH: f64 = 16.0;
/// Blur the image already has at level 0: the quarter-size average and the present pass's
/// bilinear filter (variance in quarter-res pixels).
const BLOOM_PRE_BLUR: f64 = 0.3;

/// How much of each level the present pass adds, per unit of Mix (which it multiplies by).
fn bloom_weights(scale: f64) -> [f64; BLOOM_LEVELS] {
    let s = scale.clamp(0.0, 1.0);
    std::array::from_fn(|k| BLOOM_BASE[k] + s * BLOOM_HALO[k])
}

/// For each bloom level, the extra blur (Gaussian sigma across and down, in quarter-res pixels)
/// to give its source, and whether that source is kept. A level is blurred from the one before
/// it, until a blur gets wide against the frame: light that has left the frame can't come back,
/// so blurring a wide blur again would lose far more at the edges than one blur of the full
/// width does. From there on every level is blurred straight from the last narrow one, which is
/// kept. Aspect 0.5 is round (MagicaVoxel's 0); towards 1 the glow stretches across (its 100),
/// keeping its height; towards 0 the same upright.
fn bloom_steps(aspect: f64, width: u32, height: u32) -> Vec<(f64, f64, bool)> {
    let b = (2.0 * aspect - 1.0).clamp(-1.0, 1.0);
    let (fx, fy) = if b >= 0.0 { (BLOOM_STRETCH.powf(b), 1.0) } else { (1.0, BLOOM_STRETCH.powf(-b)) };
    let (mut px, mut py) = (BLOOM_PRE_BLUR, BLOOM_PRE_BLUR); // variances of the source
    let mut hold = false;
    (0..BLOOM_LEVELS)
        .map(|k| {
            let s = BLOOM_SIGMA * height as f64 * 2f64.powi(k as i32);
            let (tx, ty) = ((s * fx).powi(2).max(px), (s * fy).powi(2).max(py));
            hold |= k > 0 && (tx.sqrt() > width as f64 / 4.0 || ty.sqrt() > height as f64 / 4.0);
            let step = ((tx - px).sqrt(), (ty - py).sqrt(), hold);
            if !hold {
                (px, py) = (tx, ty);
            }
            step
        })
        .collect()
}

/// The blur shader takes a radius (2 × sigma) of at most 48 taps: wider blurs step over pixels.
fn stride(sigma: f64) -> (f64, f32) {
    let r = sigma * 2.0;
    let step = (r / 48.0).ceil().max(1.0);
    (r / step, step as f32)
}

/// World cells as the preview shader's bit set (`inSet` in preview.wgsl.ts): (lo x, y, z,
/// size x, y, z, 0, 0), then one bit per cell of their box.
fn cell_block(cells: &[[i32; 3]]) -> Vec<u32> {
    let mut words = vec![0u32; 8];
    if cells.is_empty() {
        return words;
    }
    let lo = [0, 1, 2].map(|i| cells.iter().map(|c| c[i]).min().unwrap());
    let hi = [0, 1, 2].map(|i| cells.iter().map(|c| c[i]).max().unwrap());
    let size = [0, 1, 2].map(|i| (hi[i] - lo[i] + 1) as u32);
    let n = (size[0] * size[1] * size[2]) as usize;
    words[..6].copy_from_slice(&[lo[0] as u32, lo[1] as u32, lo[2] as u32, size[0], size[1], size[2]]);
    words.resize(8 + n.div_ceil(32), 0);
    for c in cells {
        let d = [0, 1, 2].map(|i| (c[i] - lo[i]) as u32);
        let k = (d[0] + size[0] * (d[1] + size[1] * d[2])) as usize;
        words[8 + k / 32] |= 1 << (k % 32);
    }
    words
}

#[cfg(test)]
mod shader_tests {
    use super::*;

    /// The Model view shader is the path tracer's shared part followed by preview.wgsl.
    #[test]
    fn preview_shader_is_assembled_from_the_path_tracer() {
        assert_eq!(PATHTRACE.matches(PREVIEW_MARK).count(), 1);
        let p = preview_wgsl();
        assert!(p.starts_with(&PATHTRACE[..200]) && p.ends_with(PREVIEW_MAIN));
        assert!(!p.contains(PREVIEW_MARK) && p.contains("fn voxelAt("));
        for (name, src) in shader_sources() {
            assert!(!src.contains("\\`") && !src.contains("${"), "{name}: TypeScript escapes left in the shader");
        }
    }
}

#[cfg(test)]
mod bloom_tests {
    use super::*;

    /// The blur each level ends up with (sigma across, down), following its sources.
    fn totals(aspect: f64, w: u32, h: u32) -> Vec<(f64, f64)> {
        let (mut px, mut py) = (BLOOM_PRE_BLUR, BLOOM_PRE_BLUR);
        bloom_steps(aspect, w, h)
            .into_iter()
            .map(|(sx, sy, hold)| {
                let t = (px + sx * sx, py + sy * sy);
                if !hold {
                    (px, py) = t;
                }
                (t.0.sqrt(), t.1.sqrt())
            })
            .collect()
    }

    #[test]
    fn bloom_levels_double_and_round_glows_are_round() {
        let t = totals(0.5, 270, 480);
        assert_eq!(t.len(), BLOOM_LEVELS);
        for (k, (x, y)) in t.iter().enumerate() {
            let want = BLOOM_SIGMA * 480.0 * 2f64.powi(k as i32);
            assert!((x - want).abs() < 1e-6 && (y - want).abs() < 1e-6, "level {k}");
        }
    }

    #[test]
    fn wide_levels_share_the_last_narrow_one() {
        let steps = bloom_steps(0.5, 270, 480);
        // Sigmas 1, 2, ... 256: over a quarter of the width (67.5) from 128 on.
        let held: Vec<bool> = steps.iter().map(|s| s.2).collect();
        assert_eq!(held, [false, false, false, false, false, false, false, true, true]);
    }

    #[test]
    fn size_adds_a_halo_without_touching_the_far_glow() {
        let (lo, hi) = (bloom_weights(0.01), bloom_weights(1.0));
        assert!(hi[2] > lo[2] * 5.0);
        assert!((hi[8] - lo[8]).abs() < 0.002);
        assert!(hi.iter().sum::<f64>() > lo.iter().sum::<f64>());
    }

    #[test]
    fn aspect_stretches_across() {
        // MagicaVoxel's Aspect 50 is four times wider than tall, 100 sixteen times.
        for (aspect, want) in [(0.75, 4.0), (1.0, 16.0)] {
            for (x, y) in totals(aspect, 270, 480) {
                assert!((x / y - want).abs() < 1e-6);
            }
        }
        for (x, y) in totals(0.0, 270, 480) {
            assert!((y / x - 16.0).abs() < 1e-6);
        }
    }

    #[test]
    fn wide_blurs_step_over_pixels() {
        assert_eq!(stride(10.0), (20.0, 1.0));
        let (r, step) = stride(96.0);
        assert_eq!(step, 4.0);
        assert!((r * step as f64 - 192.0).abs() < 1e-9 && r <= 48.0);
    }
}
