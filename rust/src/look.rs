//! The stylised looks and finishing touches (`settings::Look`), on the GPU. The picture goes
//! through these in order; each stage that is off is left out, and with all of them off the picture
//! is made exactly as before there were any (present.wgsl alone).
//!
//!  1. grid lines: paint on the voxels, so part of the path tracing itself (pathtrace.wgsl)
//!  2. the denoiser
//!  3. toon shading, then white balance (tone.wgsl): both are about the light in the scene, so they
//!     come before bloom, which then glows in the colours seen, and before the tone curve
//!  4. bloom, exposure, vignette, tone curve and gamma: as always (bloom.wgsl, present.wgsl)
//!  5. lens distortion and colour fringes (finish.wgsl). After bloom, because the glow is part of
//!     the picture the lens bends; after the tone curve, because pixels resampled as they are shown
//!     keep smooth edges next to bright lights, which light itself doesn't
//!  6. outlines, bent and fringed along with the picture so they stay on what they outline
//!  7. the colour grade: .cube tables are made for pictures as they are shown. It grades the ink too
//!  8. pixel art: averages what is there so far, so every block ends up exactly a palette colour
//!  9. film grain, last: it is in the film, not in the scene
//!
//! Outlines and toon shading go by what the camera sees first at each pixel. The denoiser's guides
//! would do for a still thing, but they are averages over the pixel's samples: the depth of an edge
//! pixel is of nothing that is there, and lines found in them crawl. So a few views (`views`) are
//! traced for them, each a clean picture from one place in the pixel, on the lens and in the
//! shutter's time (guide.wgsl). Lines are found in each view and averaged (lines.wgsl): smooth at
//! edges, soft where the picture is out of focus, smeared where it moves, and the same every time.

use crate::renderer::{shader, Renderer};
use crate::settings::{Camera, Frame, Look, Post, Vec3};
use std::sync::Arc;
use wgpu::util::DeviceExt;

const GUIDE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/guide.wgsl"));
pub(crate) const LINES: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/lines.wgsl"));
pub(crate) const TONE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/tone.wgsl"));
pub(crate) const FINISH: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/finish.wgsl"));

/// The guide's shader: the path tracer's, with guide.wgsl's entry point.
pub(crate) fn guide_wgsl(tracer: &str) -> String {
    format!("{tracer}{GUIDE}")
}

/// Views averaged for outlines and toon shading...
const VIEWS: u32 = 16;
/// ...and with depth of field or motion blur, where fewer would show as so many separate lines.
const BLURRED_VIEWS: u32 = 48;

/// How many views a picture gets.
pub(crate) fn views(blurred: bool) -> u32 {
    if blurred { BLURRED_VIEWS } else { VIEWS }
}
/// How strongly the ends of `post.distortion` (0.5) bend: how much further out the light at the
/// corners comes from.
const BEND: f64 = 0.6;
const HALF: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const EIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Look {
    /// Something is done to the light before bloom.
    fn tones(&self) -> bool {
        self.toon.is_some() || self.balance.is_some()
    }
    /// Something is done to the picture after the tone curve.
    pub(crate) fn finishes(&self) -> bool {
        self.distortion != 0.0 || self.chromatic > 0.0 || self.outline.is_some() || self.lut.is_some() || self.pixel.is_some() || self.grain.is_some()
    }
    /// Views are needed (`Renderer::look`).
    pub fn wants_views(&self) -> bool {
        self.outline.is_some() || self.toon.is_some()
    }
    /// ...and which object each voxel is of (`Renderer::set_objects`).
    pub fn wants_objects(&self) -> bool {
        self.outline.is_some_and(|o| o.objects)
    }
    /// A length in output pixels, in pixels being rendered.
    fn px(&self, v: f64) -> f32 {
        (v * self.scale) as f32
    }
}

/// What the views in the sums are of: when any of it changes they start over.
#[derive(Clone, PartialEq)]
struct ViewsOf {
    params: Vec<u8>,
    lines: Option<(f64, [bool; 3])>,
    changes: u64,
}

/// The GPU side of the looks: made when one is first used.
pub(crate) struct LookPasses {
    guide_module: Option<wgpu::ShaderModule>,
    guides: std::collections::HashMap<(usize, bool), wgpu::ComputePipeline>,
    edges: wgpu::ComputePipeline,
    ink: wgpu::ComputePipeline,
    tone: wgpu::ComputePipeline,
    /// develop into the output, develop for pixel art, blocks, spread.
    develop: [wgpu::RenderPipeline; 2],
    blocks: wgpu::RenderPipeline,
    spread: wgpu::RenderPipeline,
    guide_params: wgpu::Buffer,
    lines_uniform: wgpu::Buffer,
    tone_uniform: wgpu::Buffer,
    finish_uniform: wgpu::Buffer,
    /// What stands in for a buffer that isn't needed.
    none: wgpu::Buffer,
    /// Per pixel, while there are views: the view being taken, its edges, and the sums.
    views: Option<[wgpu::Buffer; 3]>,
    toned: Option<wgpu::Buffer>,
    /// The picture as shown, before and after `develop`.
    pictures: [Option<wgpu::Texture>; 2],
    cells: Option<wgpu::Texture>,
    lut: Option<(Arc<crate::lut::Lut>, wgpu::Buffer)>,
    palette: Option<(Vec<[u8; 3]>, wgpu::Buffer)>,
    objects: Option<wgpu::Buffer>,
    /// The views in the sums: how many, and of what.
    taken: u32,
    of: Option<ViewsOf>,
}

fn srgb(v: f64) -> f32 {
    let v = v.clamp(0.0, 1.0);
    (if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) as f32
}

/// A render pipeline that covers the picture, from a module with `vs`.
pub(crate) fn cover_pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, entry: &str, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: None,
        vertex: wgpu::VertexState { module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module, entry_point: Some(entry), compilation_options: Default::default(), targets: &[Some(format.into())] }),
        multiview_mask: None,
        cache: None,
    })
}

/// A point of the lens for view `k` of `n` (16 or 48; the aperture's radius is 1), evenly spread over the
/// disc or the polygon of `cam.blades` (as randomInAperture in pathtrace.wgsl).
fn lens_point(c: &Camera, k: u32, n: u32) -> [f64; 2] {
    use std::f64::consts::PI;
    // (Another order than the places in the pixel, so the two don't go together.)
    let i = k % n * 7 % n;
    let r = ((i as f64 + 0.5) / n as f64).sqrt();
    let a = i as f64 * 2.399_963_229_728_653;
    let side = if c.blades >= 3 {
        let (n, half) = (2.0 * PI / c.blades as f64, PI / c.blades as f64);
        half.cos() / ((a - c.blade_rotation.to_radians() - PI / 2.0).rem_euclid(n) - half).cos()
    } else {
        1.0
    };
    [r * side * a.cos(), r * side * a.sin()]
}

/// The camera `t` of the way through the time it moves (as cameraRay in pathtrace.wgsl).
fn camera_at(open: &Camera, close: Option<&Camera>, t: f64) -> Camera {
    let mut c = open.traced();
    if let Some(e) = close.map(|e| e.traced()) {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        let mix3 = |a: Vec3, b: Vec3| [0, 1, 2].map(|i| mix(a[i], b[i]));
        let dot = |a: Vec3, b: Vec3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |v: Vec3| v.map(|x| x / dot(v, v).sqrt().max(1e-12));
        c.position = mix3(c.position, e.position);
        c.forward = unit(mix3(c.forward, e.forward));
        let r = mix3(c.right, e.right);
        let off = dot(r, c.forward);
        c.right = unit([0, 1, 2].map(|i| r[i] - c.forward[i] * off));
        let (a, b) = (c.right, c.forward);
        c.up = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        c.scale = mix(c.scale, e.scale);
        c.focus_distance = mix(c.focus_distance, e.focus_distance);
        c.aperture = mix(c.aperture, e.aperture);
    }
    c
}

impl LookPasses {
    fn new(device: &wgpu::Device) -> Self {
        let compute = |module: &wgpu::ShaderModule, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: None, module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
        };
        let lines = shader(device, "lines", LINES);
        let tone = shader(device, "tone", TONE);
        let finish = shader(device, "finish", FINISH);
        let uniform = |label: &str, size: u64| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        LookPasses {
            guide_module: None,
            guides: Default::default(),
            edges: compute(&lines, "edges"),
            ink: compute(&lines, "ink"),
            tone: compute(&tone, "main"),
            develop: [EIGHT, HALF].map(|f| cover_pipeline(device, &finish, "develop", f)),
            blocks: cover_pipeline(device, &finish, "blocks", EIGHT),
            spread: cover_pipeline(device, &finish, "spread", EIGHT),
            guide_params: uniform("guide", crate::renderer::PARAMS_BYTES),
            lines_uniform: uniform("lines", 48),
            tone_uniform: uniform("tone", 48),
            finish_uniform: uniform("finish", 144),
            none: device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("none"), contents: &[0; 32], usage: wgpu::BufferUsages::STORAGE }),
            views: None,
            toned: None,
            pictures: [None, None],
            cells: None,
            lut: None,
            palette: None,
            objects: None,
            taken: 0,
            of: None,
        }
    }

    /// The picture has another size: the views are of the old one.
    pub(crate) fn resized(&mut self) {
        self.taken = 0;
        self.views = None;
    }

    fn marks(&self) -> &wgpu::Buffer {
        self.views.as_ref().filter(|_| self.taken > 0).map_or(&self.none, |v| &v[2])
    }
}

fn picture(device: &wgpu::Device, label: &str, width: u32, height: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn bind<'a>(binding: u32, buffer: &'a wgpu::Buffer) -> wgpu::BindGroupEntry<'a> {
    wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() }
}

fn floats(v: &[f32]) -> Vec<u8> {
    bytemuck::cast_slice(v).to_vec()
}

impl Renderer {
    fn looks(&mut self) -> &mut LookPasses {
        let device = &self.device;
        self.look.get_or_insert_with(|| LookPasses::new(device))
    }

    /// Which object each voxel is of (scene::object_ids), for outlines between objects. Needed
    /// again after the voxels or objects change (`objects_stale`).
    pub fn set_objects(&mut self, ids: &[u16]) {
        let size = (ids.len() as u64 * 2).max(8).div_ceil(4) * 4;
        let device = self.device.clone();
        let looks = self.looks();
        if looks.objects.as_ref().is_none_or(|b| b.size() < size) {
            let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
            looks.objects = Some(device.create_buffer(&wgpu::BufferDescriptor { label: Some("objects"), size: (size * 5 / 4).div_ceil(4) * 4, usage, mapped_at_creation: false }));
        }
        let buffer = looks.objects.clone().unwrap();
        self.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(ids));
        self.objects_stale = false;
        self.changes += 1;
    }

    /// The objects the voxels are of may have changed though no voxel did (grouping).
    pub fn forget_objects(&mut self) {
        self.objects_stale = true;
    }
    pub fn objects_stale(&self) -> bool {
        self.objects_stale
    }

    /// Bring the views behind outlines and toon shading up to date with `frame` as it is now, at
    /// most `count` more of them; a no-op once it has them all. For the live view and for pictures
    /// of one moment; a frame with motion blur adds its own with `add_views`.
    pub fn look(&mut self, frame: &Frame, post: &Post, count: u32) {
        if !post.look.wants_views() || self.brick_tex.is_none() || self.accum.is_none() {
            return;
        }
        let mut params = self.params_bytes(frame, [self.width, self.height], 0);
        params[43 * 4..44 * 4].fill(0); // (the sample's number)
        let of = ViewsOf { params, lines: post.look.outline.map(|o| (o.width * post.look.scale, [o.objects, o.depth, o.creases])), changes: self.changes };
        let looks = self.looks();
        let same = looks.taken > 0 && looks.of.as_ref() == Some(&of);
        let from = if same { looks.taken } else { 0 };
        let all = views(frame.camera.aperture > 0.0 || frame.camera_close.is_some());
        for k in from..all.min(from.saturating_add(count)) {
            // (Moments in an order that covers the whole time however many there are so far.)
            let t = (0.5 + k as f64 * 0.618_033_988_749_894_9).fract();
            self.add_views(frame, post, k, 1, t..t);
        }
        self.looks().of = Some(of);
    }

    /// Add views number `from` to `from + count` (0 starts the sums over), spread over `during`, a
    /// part of the time the camera of `frame` moves.
    pub(crate) fn add_views(&mut self, frame: &Frame, post: &Post, from: u32, count: u32, during: std::ops::Range<f64>) {
        if count == 0 || !post.look.wants_views() {
            return;
        }
        let shape = frame.shape.mode;
        if crate::settings::NEAR_SHAPES.contains(&crate::settings::SHAPES[shape]) {
            self.update_near();
        }
        let key = (shape, self.flagged);
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let px = self.width as u64 * self.height as u64;
        let looks = self.looks();
        looks.of = None;
        if looks.views.as_ref().is_none_or(|v| v[1].size() != px * 4) {
            looks.views = Some([16, 4, 8].map(|n| device.create_buffer(&wgpu::BufferDescriptor { label: Some("views"), size: px * n, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false })));
        }
        if !looks.guides.contains_key(&key) {
            let module = looks.guide_module.get_or_insert_with(|| shader(&device, "guide", &guide_wgsl(&crate::renderer::pathtrace_wgsl())));
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("guide"),
                layout: None,
                module,
                entry_point: Some("guide"),
                compilation_options: wgpu::PipelineCompilationOptions { constants: &[("SHAPE", key.0 as f64), ("OBJECT_FLAGS", key.1 as u32 as f64)], ..Default::default() },
                cache: None,
            });
            looks.guides.insert(key, pipeline);
        }
        let cut = crate::renderer::ground_cut(&frame.lighting, self.grid_origin[2], self.grid_dims[2]);
        let looks = self.look.as_ref().unwrap();
        let [view, edge, marks] = looks.views.as_ref().unwrap();
        let guide = &looks.guides[&key];
        let objects = looks.objects.as_ref().filter(|_| post.look.wants_objects() && !self.objects_stale);
        // (One word stands for no table: every voxel is then of one object.)
        let no_objects = wgpu::BindGroupEntry { binding: 14, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &looks.none, offset: 0, size: wgpu::BufferSize::new(4) }) };
        let bricks = self.brick_tex.as_ref().unwrap().create_view(&Default::default());
        let guide_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("guide"),
            layout: &guide.get_bind_group_layout(0),
            entries: &[
                bind(0, &looks.guide_params),
                bind(1, self.pool.as_ref().unwrap()),
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&bricks) },
                bind(3, &self.materials),
                bind(11, &self.shape_table),
                bind(12, &self.near),
                bind(13, view),
                objects.map_or(no_objects, |o| bind(14, o)),
                bind(15, marks),
            ],
        });
        let group = |p: &wgpu::ComputePipeline, more: [wgpu::BindGroupEntry; 2]| {
            let [a, b] = more;
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("lines"), layout: &p.get_bind_group_layout(0), entries: &[bind(0, &looks.lines_uniform), a, b] })
        };
        let lines = post.look.outline.map(|o| (o, group(&looks.edges, [bind(1, view), bind(2, edge)]), group(&looks.ink, [bind(2, edge), bind(3, marks)])));
        for k in from..from + count {
            let t = during.start + (during.end - during.start) * ((k - from) as f64 + 0.5) / count as f64;
            let camera = camera_at(&frame.camera, frame.camera_close.as_ref(), t);
            // A place in the pixel: evenly over it however many views there are so far.
            let place = [0.754_877_666_246_692_7, 0.569_840_290_998_053_3].map(|s| (0.5 + k as f64 * s).fract());
            let lens = if camera.aperture > 0.0 { lens_point(&camera, k, BLURRED_VIEWS).map(|v| v * camera.aperture) } else { [0.0; 2] };
            let span = if camera.panorama { std::f64::consts::PI } else { 2.0 * camera.scale } / self.height as f64;
            let fwd = camera.forward;
            let ortho = camera.orthographic && !camera.panorama;
            let moment = Frame { camera: Camera { aperture: 0.0, ..camera }, camera_close: None, lighting: frame.lighting.clone(), ..*frame };
            let mut bytes = self.params_bytes(&moment, [self.width, self.height], cut);
            bytes[79 * 4..80 * 4].copy_from_slice(&((k == 0) as u32 | (frame.matte.shadow_catcher as u32) << 1).to_ne_bytes());
            bytes[92 * 4..96 * 4].copy_from_slice(&floats(&[place[0] as f32, place[1] as f32, lens[0] as f32, lens[1] as f32]));
            queue.write_buffer(&looks.guide_params, 0, &bytes);
            if let Some((o, ..)) = &lines {
                let mut b: Vec<u8> = bytemuck::cast_slice(&[self.width, self.height]).to_vec();
                b.extend(floats(&[post.look.px(o.width).max(0.35) / 2.0, span as f32, fwd[0] as f32, fwd[1] as f32, fwd[2] as f32, ortho as u32 as f32, place[0] as f32, place[1] as f32]));
                b.extend_from_slice(bytemuck::cast_slice(&[o.objects as u32 | (o.depth as u32) << 1 | (o.creases as u32) << 2, 0]));
                queue.write_buffer(&looks.lines_uniform, 0, &b);
            }
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                let mut run = |p: &wgpu::ComputePipeline, g: &wgpu::BindGroup| {
                    pass.set_pipeline(p);
                    pass.set_bind_group(0, g, &[]);
                    pass.dispatch_workgroups(self.width.div_ceil(8), self.height.div_ceil(8), 1);
                };
                run(guide, &guide_group);
                if let Some((_, edges, ink)) = &lines {
                    run(&looks.edges, edges);
                    run(&looks.ink, ink);
                }
            }
            queue.submit([enc.finish()]);
        }
        self.look.as_mut().unwrap().taken = from + count;
    }

    /// Have ready what `post`'s looks need, before the picture is encoded.
    pub(crate) fn prepare_look(&mut self, p: &Post) {
        let l = &p.look;
        if !l.tones() && !l.finishes() {
            return;
        }
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let (w, h) = (self.width, self.height);
        if l.finishes() && self.present_half.is_none() {
            self.present_half = Some(cover_pipeline(&device, &shader(&device, "present", crate::renderer::PRESENT), "fs", HALF));
        }
        if l.finishes() && self.matte > 0 && self.present_alpha_half.is_none() {
            self.present_alpha_half = Some(cover_pipeline(&device, &shader(&device, "present alpha", crate::renderer::PRESENT_ALPHA), "fs", HALF));
        }
        let looks = self.looks();
        let px = w as u64 * h as u64;
        if l.tones() && looks.toned.as_ref().is_none_or(|b| b.size() != px * 16) {
            looks.toned = Some(device.create_buffer(&wgpu::BufferDescriptor { label: Some("toned"), size: px * 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false }));
        }
        let mut fit = |at: usize| {
            if looks.pictures[at].as_ref().is_none_or(|t| (t.width(), t.height()) != (w, h)) {
                looks.pictures[at] = Some(picture(&device, "picture", w, h, HALF));
            }
        };
        if l.finishes() {
            fit(0);
        }
        if let Some(pixel) = &l.pixel {
            fit(1);
            let size = l.px(pixel.size).max(1.0);
            let n = [w, h].map(|v| ((v as f32 - 0.5) / size).floor() as u32 + 1);
            if looks.cells.as_ref().is_none_or(|t| [t.width(), t.height()] != n) {
                looks.cells = Some(picture(&device, "blocks", n[0], n[1], EIGHT));
            }
            if !pixel.colours.is_empty() && looks.palette.as_ref().is_none_or(|(c, _)| *c != pixel.colours) {
                let data: Vec<[f32; 4]> = pixel
                    .colours
                    .iter()
                    .flat_map(|&c| {
                        let o = crate::palettes::oklab(c);
                        [[c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 0.0], [o[0] as f32, o[1] as f32, o[2] as f32, 0.0]]
                    })
                    .collect();
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("palette"), contents: bytemuck::cast_slice(&data), usage: wgpu::BufferUsages::STORAGE });
                looks.palette = Some((pixel.colours.clone(), buffer));
            }
        }
        if let Some((lut, _)) = &l.lut {
            if looks.lut.as_ref().is_none_or(|(have, _)| !Arc::ptr_eq(have, lut)) {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("colour grade"), contents: bytemuck::cast_slice(&lut.table()), usage: wgpu::BufferUsages::STORAGE });
                looks.lut = Some((lut.clone(), buffer));
            }
        }
        if l.finishes() {
            // Barrel: the light at the corners comes from further out, so zoom in until it is in
            // the picture again. Pincushion bends the edges inwards: there is nothing to hide.
            let bend = -l.distortion * BEND;
            let fringe = l.px(l.chromatic) as f64 / ((w as f64).hypot(h as f64) / 2.0);
            let zoom = 1.0 / ((1.0 + bend.max(0.0)) * (1.0 + fringe));
            let taken = looks.taken;
            let ink = l.outline.filter(|_| taken > 0).map_or([0.0; 4], |o| [srgb(o.color[0]), srgb(o.color[1]), srgb(o.color[2]), 1.0 / taken as f32]);
            let grain = l.grain.map_or([0.0; 4], |(amount, size)| [amount as f32, l.px(size).max(1.0), 0.0, 0.0]);
            let ends = |v: Vec3, w: f64| [v[0] as f32, v[1] as f32, v[2] as f32, w as f32];
            let (lo, hi) = l.lut.as_ref().map_or(([0.0; 4], [1.0, 1.0, 1.0, 0.0]), |(t, k)| (ends(t.min, t.size as f64), ends(t.max, *k)));
            let block = l.pixel.as_ref().map_or([1.0, 0.0, 0.0, 0.0], |p| [l.px(p.size).max(1.0), p.dither as f32, p.colours.len() as f32, 0.0]);
            let mut b: Vec<u8> = bytemuck::cast_slice(&[w, h, (self.matte > 0) as u32, 0]).to_vec();
            b.extend(floats(&[bend as f32, zoom as f32, 1.0 - fringe as f32, 1.0 + fringe as f32]));
            b.extend(floats(&ink));
            b.extend(floats(&grain));
            b.extend_from_slice(bytemuck::cast_slice(&[l.frame as u32, l.pixel.is_some() as u32, 0, 0]));
            [lo, hi, block].iter().for_each(|v| b.extend(floats(v)));
            queue.write_buffer(&self.look.as_ref().unwrap().finish_uniform, 0, &b);
        }
    }

    /// Toon shading and white balance: the buffer their result (an average) is in, if either is on.
    pub(crate) fn encode_tone<'a>(&'a self, enc: &mut wgpu::CommandEncoder, p: &Post, source: &wgpu::Buffer, samples: f32) -> Option<&'a wgpu::Buffer> {
        if !p.look.tones() {
            return None;
        }
        let looks = self.look.as_ref()?;
        let toned = looks.toned.as_ref()?;
        let g = p.look.balance.unwrap_or([1.0; 3]);
        let (bands, soft) = p.look.toon.map_or((0.0, 0.0), |t| (t.bands as f32, t.softness as f32));
        let mut b: Vec<u8> = bytemuck::cast_slice(&[self.width, self.height]).to_vec();
        b.extend(floats(&[samples, self.samples.max(1) as f32, g[0] as f32, g[1] as f32, g[2] as f32, p.exposure as f32, bands, soft, looks.taken as f32]));
        b.extend_from_slice(bytemuck::bytes_of(&((self.matte > 0) as u32)));
        self.queue.write_buffer(&looks.tone_uniform, 0, &b);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tone"),
            layout: &looks.tone.get_bind_group_layout(0),
            entries: &[bind(0, &looks.tone_uniform), bind(1, source), bind(2, self.feat.as_ref()?), bind(3, looks.marks()), bind(4, toned)],
        });
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&looks.tone);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(self.width.div_ceil(8), self.height.div_ceil(8), 1);
        Some(toned)
    }

    /// Where the picture as shown goes when more is done to it.
    pub(crate) fn unfinished(&self, p: &Post) -> Option<&wgpu::Texture> {
        self.look.as_ref().filter(|_| p.look.finishes())?.pictures[0].as_ref()
    }

    /// From `unfinished` to `target`: everything after the tone curve. `checker`: the squares to
    /// draw behind a transparent picture on screen, 0 to leave it transparent.
    pub(crate) fn encode_finish(&self, enc: &mut wgpu::CommandEncoder, p: &Post, target: &wgpu::Texture, checker: f32) {
        let Some(looks) = self.look.as_ref().filter(|_| p.look.finishes()) else { return };
        self.queue.write_buffer(&looks.finish_uniform, 12, bytemuck::bytes_of(&checker));
        let mut draw = |pipeline: &wgpu::RenderPipeline, to: &wgpu::Texture, (at, from): (u32, &wgpu::Texture), more: &[wgpu::BindGroupEntry]| {
            let from = from.create_view(&Default::default());
            let mut entries = vec![bind(0, &looks.finish_uniform), wgpu::BindGroupEntry { binding: at, resource: wgpu::BindingResource::TextureView(&from) }];
            entries.extend_from_slice(more);
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("finish"), layout: &pipeline.get_bind_group_layout(0), entries: &entries });
            let view = to.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("finish"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        };
        let lut = looks.lut.as_ref().map_or(&looks.none, |l| &l.1);
        let more = [bind(2, looks.marks()), bind(3, lut)];
        let [Some(shown), developed] = &looks.pictures else { return };
        let (Some(_), Some(developed), Some(cells)) = (&p.look.pixel, developed, &looks.cells) else {
            return draw(&looks.develop[0], target, (1, shown), &more);
        };
        draw(&looks.develop[1], developed, (1, shown), &more);
        let palette = looks.palette.as_ref().map_or(&looks.none, |p| &p.1);
        draw(&looks.blocks, cells, (1, developed), &[bind(4, palette)]);
        draw(&looks.spread, target, (5, cells), &[]);
    }
}
