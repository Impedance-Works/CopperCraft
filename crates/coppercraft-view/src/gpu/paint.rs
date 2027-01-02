//! Sending the kept shapes to the graphics card and drawing them in egui's own pass.

use egui_wgpu::wgpu::{self, util::DeviceExt as _};
use egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Bytes on their way to the graphics card, and the buffer they went to.
pub(super) struct Upload {
    usage: wgpu::BufferUsages,
    state: Mutex<State>,
    /// Set when the bytes are gone with the device they were sent to: the board is then put
    /// together again.
    lost: Arc<AtomicBool>,
    /// In bytes.
    pub(super) size: usize,
}

struct State {
    whole: Option<Vec<u8>>,
    /// What changed since: where, and the newest bytes there. A primitive always writes the same
    /// place, so a long drag of something that is not drawn does not pile up.
    changed: BTreeMap<u64, Vec<u8>>,
    /// Which [`Pipelines`] it was made beside, and the buffer.
    made: Option<(u64, wgpu::Buffer)>,
}

impl Upload {
    pub(super) fn new(bytes: &[u8], usage: wgpu::BufferUsages, lost: &Arc<AtomicBool>) -> Arc<Self> {
        let state = State { whole: Some(bytes.to_vec()), changed: BTreeMap::new(), made: None };
        Arc::new(Self { usage, size: bytes.len(), state: Mutex::new(state), lost: lost.clone() })
    }

    /// Write `bytes` at byte `at` before the next frame.
    pub(super) fn change(&self, at: usize, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &mut state.whole {
            Some(whole) => whole[at..at + bytes.len()].copy_from_slice(bytes),
            None => drop(state.changed.insert(at as u64, bytes.to_vec())),
        }
    }

    fn send(&self, on: u64, device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(whole) = state.whole.take() {
            let usage = self.usage | wgpu::BufferUsages::COPY_DST;
            state.made = Some((on, device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("board"), contents: &whole, usage })));
        }
        let changed = std::mem::take(&mut state.changed);
        match &state.made {
            Some((made, buffer)) if *made == on => changed.iter().for_each(|(at, bytes)| queue.write_buffer(buffer, *at, bytes)),
            _ => {
                state.made = None;
                self.lost.store(true, Ordering::Relaxed);
            }
        }
    }

    fn buffer(&self) -> Option<wgpu::Buffer> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).made.as_ref().map(|m| m.1.clone())
    }
}

#[cfg(test)]
impl Upload {
    /// All its bytes, while they were not sent.
    pub(super) fn unsent(&self) -> Option<Vec<u8>> {
        self.state.lock().unwrap().whole.clone()
    }

    pub(super) fn as_if_sent(&self) {
        self.state.lock().unwrap().whole = None;
    }

    /// How many bytes the next frame sends.
    pub(super) fn waiting(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.whole.as_ref().map_or(0, Vec::len) + state.changed.values().map(Vec::len).sum::<usize>()
    }
}

/// One view of a board, as board.wgsl reads it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct View {
    pub centre: [i32; 2],
    pub rest: [f32; 2],
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub zoom: f32,
    pub point: f32,
    pub linear: u32,
    pub unused: u32,
}

/// Something drawn in one go.
pub(super) enum Step {
    Shapes { shapes: Arc<Upload>, ink: Arc<Upload>, runs: Vec<Range<u32>> },
    /// Runs of triangles, each with its place in `ink`.
    Fills { points: Arc<Upload>, tris: Arc<Upload>, ink: Arc<Upload>, runs: Vec<(Range<u32>, u32)> },
}

/// The steps between two lots of names.
pub(super) struct Board {
    pub view: View,
    pub format: wgpu::TextureFormat,
    pub steps: Vec<Step>,
    pub bind: Mutex<Option<wgpu::BindGroup>>,
}

static MADE: AtomicU64 = AtomicU64::new(0);

/// Kept with egui's renderer, so a new graphics card starts without.
struct Pipelines {
    /// Tells them from those of another renderer: a device compares equal to one of another instance.
    number: u64,
    layout: wgpu::BindGroupLayout,
    shapes: wgpu::RenderPipeline,
    fills: wgpu::RenderPipeline,
}

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("board"), source: wgpu::ShaderSource::Wgsl(include_str!("board.wgsl").into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("board"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let over = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("board"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        // As egui blends.
        let part = |src_factor, dst_factor| wgpu::BlendComponent { src_factor, dst_factor, operation: wgpu::BlendOperation::Add };
        let blend = wgpu::BlendState {
            color: part(wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrcAlpha),
            alpha: part(wgpu::BlendFactor::OneMinusDstAlpha, wgpu::BlendFactor::One),
        };
        let make = |vs, fs, topology, buffers: &[Option<wgpu::VertexBufferLayout>]| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("board"),
            layout: Some(&over),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers },
            primitive: wgpu::PrimitiveState { topology, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let shape = wgpu::vertex_attr_array![0 => Sint32x2, 1 => Sint32x2, 2 => Float32, 3 => Float32, 4 => Float32, 5 => Uint32];
        let (shape_ink, point, fill_ink) = (wgpu::vertex_attr_array![6 => Unorm8x4], wgpu::vertex_attr_array![0 => Sint32x2], wgpu::vertex_attr_array![1 => Unorm8x4]);
        let each = |array_stride, attributes| Some(wgpu::VertexBufferLayout { array_stride, step_mode: wgpu::VertexStepMode::Instance, attributes });
        let corner = Some(wgpu::VertexBufferLayout { array_stride: 8, step_mode: wgpu::VertexStepMode::Vertex, attributes: &point });
        Self {
            number: MADE.fetch_add(1, Ordering::Relaxed),
            shapes: make("shape_vs", "shape_fs", wgpu::PrimitiveTopology::TriangleStrip, &[each(size_of::<super::Mark>() as u64, &shape), each(4, &shape_ink)]),
            fills: make("fill_vs", "fill_fs", wgpu::PrimitiveTopology::TriangleList, &[corner, each(4, &fill_ink)]),
            layout,
        }
    }
}

/// Make the pipelines for `format`; false when the driver does not take them.
pub(super) fn prepared(device: &wgpu::Device, format: wgpu::TextureFormat, kept: &mut CallbackResources) -> bool {
    let wrong = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = Pipelines::new(device, format);
    let good = pollster::block_on(wrong.pop()).is_none();
    if good {
        kept.insert(made);
    }
    good
}

impl CallbackTrait for Board {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, screen: &ScreenDescriptor, _: &mut wgpu::CommandEncoder, kept: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        if kept.get::<Pipelines>().is_none() {
            kept.insert(Pipelines::new(device, self.format));
        }
        let Some(pipelines) = kept.get::<Pipelines>() else { return vec![] };
        let on = pipelines.number;
        for step in &self.steps {
            match step {
                Step::Shapes { shapes, ink, .. } => [shapes, ink].into_iter().for_each(|u| u.send(on, device, queue)),
                Step::Fills { points, tris, ink, .. } => [points, tris, ink].into_iter().for_each(|u| u.send(on, device, queue)),
            }
        }
        let size = screen.size_in_pixels.map(|n| n as f32);
        let view = View { size, linear: u32::from(self.format.is_srgb()), ..self.view };
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("board view"), contents: bytemuck::bytes_of(&view), usage: wgpu::BufferUsages::UNIFORM });
        let entries = &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }];
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("board view"), layout: &pipelines.layout, entries });
        *self.bind.lock().unwrap_or_else(PoisonError::into_inner) = Some(bind);
        vec![]
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, kept: &CallbackResources) {
        let bind = self.bind.lock().unwrap_or_else(PoisonError::into_inner);
        let (Some(bind), Some(pipelines)) = (&*bind, kept.get::<Pipelines>()) else { return };
        let [w, h] = info.screen_size_px.map(|n| n as f32);
        pass.set_viewport(0.0, 0.0, w, h, 0.0, 1.0);
        pass.set_bind_group(0, bind, &[]);
        for step in &self.steps {
            match step {
                Step::Shapes { shapes, ink, runs } => {
                    let (Some(shapes), Some(ink)) = (shapes.buffer(), ink.buffer()) else { continue };
                    pass.set_pipeline(&pipelines.shapes);
                    pass.set_vertex_buffer(0, shapes.slice(..));
                    pass.set_vertex_buffer(1, ink.slice(..));
                    runs.iter().for_each(|r| pass.draw(0..4, r.clone()));
                }
                Step::Fills { points, tris, ink, runs } => {
                    let (Some(points), Some(tris), Some(ink)) = (points.buffer(), tris.buffer(), ink.buffer()) else { continue };
                    pass.set_pipeline(&pipelines.fills);
                    pass.set_vertex_buffer(0, points.slice(..));
                    pass.set_vertex_buffer(1, ink.slice(..));
                    pass.set_index_buffer(tris.slice(..), wgpu::IndexFormat::Uint32);
                    runs.iter().for_each(|(r, n)| pass.draw_indexed(r.clone(), 0, *n..*n + 1));
                }
            }
        }
    }
}
