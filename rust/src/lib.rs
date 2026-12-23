//! Magic Prism: the wgpu path tracer shared by the native Magic Mirror app, the `prism`
//! render farm worker and the command-line renderer. The WGSL shaders live in rust/shaders; the web app reads the same files.

pub mod coordinator;
pub mod farm;
pub mod hdr;
pub mod inspect;
pub mod lights;
pub mod look;
pub mod lut;
pub mod materials;
pub mod palettes;
pub mod passes;
pub mod renderer;
pub mod scene;
pub mod scenes;
pub mod setting_defs;
pub mod settings;
pub mod shape_table;
pub mod version;
pub mod vox;
pub mod vox_settings;
pub mod vox_write;

use renderer::{encode_png, Renderer};
use scene::SceneBaker;
use settings::Snapshot;

/// Everything needed to render frames of one scene with one set of settings.
pub struct Session {
    pub renderer: Renderer,
    pub baker: SceneBaker,
    pub settings: Snapshot,
    /// The frames of the whole job, first and last: the depth pass's range is one for all of them.
    /// The frame it started with until `set_job`.
    pub job: (i32, i32),
    /// The render passes of the last frame rendered (`out.passes`), as (pass, PNG).
    pub passes: Vec<(&'static str, Vec<u8>)>,
    /// The depth pass's range for the job, once worked out.
    depth_range: Option<(f64, f64)>,
}

impl Session {
    pub fn new(renderer: Renderer, vox_bytes: &[u8], mut settings: Snapshot, hdr: Option<&[u8]>, first_frame: i32) -> Result<Self, String> {
        let file = vox::parse(vox_bytes)?;
        palettes::resolve_scene(&mut settings, &file);
        let baker = SceneBaker::new(file, first_frame)?;
        let mut r = renderer;
        if let Some(h) = hdr {
            r.set_environment(&hdr::load_environment(h)?);
        }
        r.set_scene(&baker.grid, &materials::build_material_table(&baker.file))?;
        r.set_lights(&baker.grid, lights::pack(&settings, first_frame as f64));
        let (w, h) = settings::output_size(&settings);
        r.resize(w, h);
        Ok(Session { renderer: r, baker, settings, job: (first_frame, first_frame), passes: vec![], depth_range: None })
    }

    /// The frames of the job this frame is part of (see `job`).
    pub fn set_job(&mut self, first: i32, last: i32) {
        self.job = (first, last.max(first));
        self.depth_range = None;
    }

    /// The `<name>.passes.json` that goes with the job's render passes, None without any.
    pub fn passes_doc(&self) -> Option<String> {
        passes::doc(&self.baker.file, &self.settings, self.job)
    }

    /// Render one frame to PNG bytes, reporting samples done; `progress` returning false cancels
    /// (and the result is Ok(None)). With motion blur on (`mb.enabled`) the samples are shared
    /// out over the time the shutter is open (settings::slices), all into the one picture. The
    /// render passes asked for are left in `passes`.
    pub fn render_frame_with(&mut self, frame: i32, samples: u32, progress: &mut dyn FnMut(u32) -> bool) -> Result<Option<Vec<u8>>, String> {
        settings::apply_camera_keys(&mut self.settings, frame as f64);
        // (What film grain goes by.)
        self.settings.set("anim.frame", serde_json::json!(frame));
        let post = settings::post(&self.settings);
        let mut f = settings::frame(&self.settings, self.baker.grid.origin[2] as f64);
        let slices = settings::slices(&self.settings, frame as f64, samples)
            .unwrap_or_else(|| vec![settings::Slice { time: frame as f64, camera: f.camera.clone(), camera_close: None, samples }]);
        let mut done = 0;
        self.passes.clear();
        let mut taken = passes::Taken::new(&self.settings, self.renderer.width, self.renderer.height, samples);
        let count = slices.len() as u32;
        let mut views = 0;
        let all_views = look::views(f.camera.aperture > 0.0 || slices.iter().any(|s| s.camera_close.is_some()) || count > 1);
        for slice in slices {
            // (Only what moved since the last slice is baked and uploaded: with nothing moving
            // the slices cost nothing.)
            let boxes = self.baker.set_moment(slice.time);
            self.renderer.update_regions(&self.baker.grid, &boxes);
            self.renderer.set_lights(&self.baker.grid, lights::pack(&self.settings, slice.time));
            // Those start the picture over when something changed; the samples so far stay.
            self.renderer.samples = done;
            f.camera = slice.camera;
            f.camera_close = slice.camera_close;
            let end = done + slice.samples;
            if post.look.wants_objects() && self.renderer.objects_stale() {
                self.renderer.set_objects(&self.baker.object_ids());
            }
            // Outlines and toon shading: this part of the shutter's share of the views.
            let n = all_views.div_ceil(count);
            self.renderer.add_views(&f, &post, views, n, 0.0..1.0);
            views += n;
            if let Some(t) = &mut taken {
                t.take(&mut self.renderer, &self.baker, &f, done, slice.samples);
            }
            while done < end {
                let n = (end - done).min(8);
                self.renderer.trace(&f, n);
                self.renderer.wait();
                done += n;
                if !progress(done) {
                    return Ok(None);
                }
            }
        }
        if let Some(t) = taken {
            let range = *self.depth_range.get_or_insert_with(|| passes::depth_range(&self.baker.file, &self.settings, self.job));
            self.passes = t.finish(&self.renderer, range)?;
        }
        let px = self.renderer.read_pixels(&post);
        encode_png(self.renderer.width, self.renderer.height, &px).map(Some)
    }

    /// Render one frame to PNG bytes.
    pub fn render_frame(&mut self, frame: i32, samples: u32) -> Result<Vec<u8>, String> {
        self.render_frame_with(frame, samples, &mut |_| true)?.ok_or_else(|| "render stopped".into())
    }
}
