//! Drawing the frames of a `COPPERCRAFT_FPS` run. Its window is hidden, and the system gives a hidden
//! window nothing to draw on: eframe then stops before it sends anything to the graphics card. So
//! while a run counts, its frames are drawn here instead, into a picture of the window's size, one step
//! after another with nothing waiting for the screen. Stages: "triangles" (egui cuts the shapes),
//! "upload", "encode" (the draw commands) and "gpu" (until the graphics card is done).
use super::stages;
use eframe::egui_wgpu::{RenderState, Renderer, RendererOptions, ScreenDescriptor, wgpu};

pub struct FpsPaint {
    gpu: RenderState,
    renderer: Renderer,
    target: Option<wgpu::Texture>,
}

impl FpsPaint {
    /// Draw the frames of a timing run, when this is one.
    pub fn install(cc: &eframe::CreationContext) {
        if let (true, Some(gpu)) = (std::env::var_os("COPPERCRAFT_FPS").is_some(), &cc.wgpu_render_state) {
            let renderer = Renderer::new(&gpu.device, gpu.target_format, RendererOptions::default());
            cc.egui_ctx.add_plugin(Self { gpu: gpu.clone(), renderer, target: None });
        }
    }

    fn paint(&mut self, jobs: &[egui::ClippedPrimitive], screen: &ScreenDescriptor) {
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let [width, height] = screen.size_in_pixels;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        if self.target.as_ref().is_none_or(|t| t.size() != size) {
            self.target = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("timed frame"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.gpu.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            }));
        }
        let Some(target) = &self.target else { return };
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut commands = {
            let _t = stages::time("upload");
            self.renderer.update_buffers(device, queue, &mut encoder, jobs, screen)
        };
        {
            let _t = stages::time("encode");
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.create_view(&Default::default()),
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            self.renderer.render(&mut pass.forget_lifetime(), jobs, screen);
            commands.push(encoder.finish());
            queue.submit(commands);
        }
        let _t = stages::time("gpu");
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }
}

impl egui::Plugin for FpsPaint {
    fn debug_name(&self) -> &'static str {
        "FpsPaint"
    }

    fn output_hook(&mut self, ctx: &egui::Context, out: &mut egui::FullOutput) {
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                self.renderer.update_texture(&self.gpu.device, &self.gpu.queue, *id, delta);
            }
        }
        if stages::on() {
            let jobs = {
                let _t = stages::time("triangles");
                ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point)
            };
            let size = ctx.viewport_rect().size() * out.pixels_per_point;
            self.paint(&jobs, &ScreenDescriptor { size_in_pixels: [size.x.round() as u32, size.y.round() as u32], pixels_per_point: out.pixels_per_point });
            let _t = stages::time("triangles");
            drop(jobs);
        }
        for id in &out.textures_delta.free {
            self.renderer.free_texture(id);
        }
    }
}
