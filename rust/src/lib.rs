//! Magic Prism: the wgpu path tracer shared by the native Magic Mirror app, the `prism`
//! render farm worker and the command-line renderer. The WGSL shaders live in rust/shaders; the web app reads the same files.

pub mod coordinator;
pub mod farm;
pub mod hdr;
pub mod inspect;
pub mod lights;
pub mod materials;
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
}

impl Session {
    pub fn new(renderer: Renderer, vox_bytes: &[u8], settings: Snapshot, hdr: Option<&[u8]>, first_frame: i32) -> Result<Self, String> {
        let file = vox::parse(vox_bytes)?;
        let baker = SceneBaker::new(file, first_frame)?;
        let mut r = renderer;
        if let Some(h) = hdr {
            r.set_environment(&hdr::load_environment(h)?);
        }
        r.set_scene(&baker.grid, &materials::build_material_table(&baker.file))?;
        r.set_lights(&baker.grid, lights::pack(&settings, first_frame as f64));
        let (w, h) = settings::output_size(&settings);
        r.resize(w, h);
        Ok(Session { renderer: r, baker, settings })
    }

    /// Render one frame to PNG bytes, reporting samples done; `progress` returning false cancels
    /// (and the result is Ok(None)).
    pub fn render_frame_with(&mut self, frame: i32, samples: u32, progress: &mut dyn FnMut(u32) -> bool) -> Result<Option<Vec<u8>>, String> {
        let boxes = self.baker.set_time(frame);
        self.renderer.update_regions(&self.baker.grid, &boxes);
        self.renderer.samples = 0;
        settings::apply_camera_keys(&mut self.settings, frame as f64);
        self.renderer.set_lights(&self.baker.grid, lights::pack(&self.settings, frame as f64));
        let f = settings::frame(&self.settings, self.baker.grid.origin[2] as f64);
        let mut done = 0;
        while done < samples {
            let n = (samples - done).min(8);
            self.renderer.trace(&f, n);
            self.renderer.wait();
            done += n;
            if !progress(done) {
                return Ok(None);
            }
        }
        let px = self.renderer.read_pixels(&settings::post(&self.settings));
        encode_png(self.renderer.width, self.renderer.height, &px).map(Some)
    }

    /// Render one frame to PNG bytes.
    pub fn render_frame(&mut self, frame: i32, samples: u32) -> Result<Vec<u8>, String> {
        let boxes = self.baker.set_time(frame);
        self.renderer.update_regions(&self.baker.grid, &boxes);
        self.renderer.samples = 0;
        settings::apply_camera_keys(&mut self.settings, frame as f64);
        let f = settings::frame(&self.settings, self.baker.grid.origin[2] as f64);
        let mut done = 0;
        while done < samples {
            let n = (samples - done).min(8);
            self.renderer.trace(&f, n);
            self.renderer.wait();
            done += n;
        }
        let px = self.renderer.read_pixels(&settings::post(&self.settings));
        encode_png(self.renderer.width, self.renderer.height, &px)
    }
}

