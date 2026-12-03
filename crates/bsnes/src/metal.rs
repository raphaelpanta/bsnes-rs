//! Metal renderer for the GUI (ruby's video driver on macOS, now Metal instead of OpenGL):
//! paints egui's tessellated output into a CAMetalLayer drawable, runs viewport paint callbacks
//! (the emulator frame and `.shader` packages) in between, and reads frames back for screenshots.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::Message;
use objc2_foundation::NSString;
use objc2_metal::*;

pub type Device = ProtocolObject<dyn MTLDevice>;
pub type CommandBuffer = ProtocolObject<dyn MTLCommandBuffer>;
pub type Texture = ProtocolObject<dyn MTLTexture>;
type Buffer = ProtocolObject<dyn MTLBuffer>;

/// Arguments of a viewport paint callback.
pub struct CallbackContext<'a> {
    pub device: &'a Device,
    pub cmd: &'a CommandBuffer,
    /// The render target (the window's drawable): BGRA8Unorm, or RGBA16Float with HDR output.
    pub target: &'a Texture,
    /// Brightest value `target` can show relative to SDR white (1.0 unless HDR output is on).
    pub headroom: f32,
    /// The callback's rectangle in target pixels (x, y, w, h), top-left origin.
    pub rect_px: (i32, i32, i32, i32),
    /// Set to wait for the GPU after this frame (Video > GPU sync, ruby `setFlush`).
    pub flush: &'a Cell<bool>,
}

/// An `egui::PaintCallback` payload understood by this renderer.
pub struct Callback(pub Box<dyn Fn(&CallbackContext) + Send + Sync>);

impl Callback {
    pub fn new(f: impl Fn(&CallbackContext) + Send + Sync + 'static) -> Callback {
        Callback(Box::new(f))
    }
}

/// The emulator frame for the direct path (Video > Shader None/Blur), as `Video` produced it.
#[derive(Default)]
pub struct FrameData {
    /// 0x00RRGGBB pixels, `width` per row (the bytes are already in BGRA order).
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    /// Bilinear (Blur) instead of nearest (None) sampling.
    pub linear: bool,
    /// Bumped on every new frame; the renderer uploads only when it changes.
    pub generation: u64,
}

pub type SharedFrame = Arc<Mutex<FrameData>>;

/// An `egui::PaintCallback` payload: draw the frame over the callback rect exactly like
/// `Painter::image(texture, rect, uv 0..1, WHITE)` did (same mesh, scissor, vertex shader and
/// blending), but uploaded straight from the `u32` frame into a persistent BGRA8 texture instead
/// of going through RGBA bytes, a `ColorImage` and an egui texture delta.
pub struct FrameImage(pub SharedFrame);

const SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct EguiVertex { packed_float2 pos; packed_float2 uv; uchar4 color; };
struct VOut { float4 position [[position]]; float2 uv; float4 color; };
vertex VOut egui_vs(const device EguiVertex* v [[buffer(0)]], constant float2& screen [[buffer(1)]], uint vid [[vertex_id]]) {
    VOut o;
    float2 p = float2(v[vid].pos);
    o.position = float4(2.0 * p.x / screen.x - 1.0, 1.0 - 2.0 * p.y / screen.y, 0.0, 1.0);
    o.uv = float2(v[vid].uv);
    o.color = float4(v[vid].color) / 255.0;
    return o;
}
// egui: premultiplied colors in gamma space, blended in gamma space (like egui_glow)
fragment float4 egui_fs(VOut i [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {
    return i.color * t.sample(s, i.uv);
}
// the emulator frame: BGRA8 with alpha byte 0, drawn opaque (as the old RGBA texture, alpha 255)
fragment float4 frame_fs(VOut i [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {
    return i.color * float4(t.sample(s, i.uv).rgb, 1.0);
}
"#;

/// Frames the CPU may be ahead of the GPU: per-frame buffers and frame textures are rings of
/// this size, and a slot is reused only once the command buffer that last read it completed.
const IN_FLIGHT: usize = 3;

/// Make a resource last read by `cmd` writable: waits for `cmd` if it was committed. Returns
/// false if `cmd` was never committed (it is still being encoded): the caller must not overwrite
/// the resource and takes a new one instead.
fn wait_idle(cmd: &Option<Retained<CommandBuffer>>) -> bool {
    let Some(c) = cmd else { return true };
    match c.status() {
        MTLCommandBufferStatus::NotEnqueued => false,
        MTLCommandBufferStatus::Enqueued | MTLCommandBufferStatus::Committed | MTLCommandBufferStatus::Scheduled => {
            c.waitUntilCompleted();
            true
        }
        _ => true,
    }
}

/// Grow-only shared buffer holding at least `len` bytes.
fn ensure_buffer(device: &Device, buf: &mut Option<Retained<Buffer>>, len: usize) -> Option<Retained<Buffer>> {
    let len = len.max(4);
    if buf.as_ref().is_none_or(|b| b.length() < len) {
        *buf = device.newBufferWithLength_options(len.next_power_of_two().max(4096), MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined);
    }
    buf.clone()
}

#[derive(Default)]
struct PaintSlot {
    vertices: Option<Retained<Buffer>>,
    indices: Option<Retained<Buffer>>,
    used_by: Option<Retained<CommandBuffer>>,
}

struct FrameTexture {
    texture: Retained<Texture>,
    used_by: Option<Retained<CommandBuffer>>,
}

struct FrameTextures {
    ring: [Option<FrameTexture>; IN_FLIGHT],
    current: Option<usize>,
    /// (source, generation) held by `current`; the Weak keeps the source's address from being
    /// reused by another frame source
    key: Option<(std::sync::Weak<Mutex<FrameData>>, u64)>,
    nearest: Retained<ProtocolObject<dyn MTLSamplerState>>,
    linear: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

struct EguiTexture {
    texture: Retained<Texture>,
    sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

/// The render pipeline states for one target pixel format.
#[derive(Clone)]
struct Pipelines {
    /// egui meshes, premultiplied alpha blending
    egui: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// no blending: Primitive::Clear writes transparent black
    opaque: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// the egui pipeline with `frame_fs`
    frame: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
}

pub struct Renderer {
    pub device: Retained<Device>,
    pub queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    /// Passed to paint callbacks as `CallbackContext::headroom` (the host sets it per frame).
    pub headroom: f32,
    functions: [Retained<ProtocolObject<dyn MTLFunction>>; 3],
    /// built on first use of a target format (BGRA8Unorm; RGBA16Float with HDR output)
    pipelines: HashMap<MTLPixelFormat, Pipelines>,
    textures: HashMap<egui::TextureId, EguiTexture>,
    slots: [PaintSlot; IN_FLIGHT],
    slot: usize,
    frame: FrameTextures,
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

impl Renderer {
    pub fn new() -> Result<Renderer, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        Renderer::with_device(device)
    }

    pub fn with_device(device: Retained<Device>) -> Result<Renderer, String> {
        let queue = device.newCommandQueue().ok_or("newCommandQueue failed")?;
        let library = device.newLibraryWithSource_options_error(&ns(SHADER), None).map_err(|e| e.localizedDescription().to_string())?;
        let vs = library.newFunctionWithName(&ns("egui_vs")).ok_or("egui_vs missing")?;
        let fs = library.newFunctionWithName(&ns("egui_fs")).ok_or("egui_fs missing")?;
        let frame_fs = library.newFunctionWithName(&ns("frame_fs")).ok_or("frame_fs missing")?;
        let functions = [vs, fs, frame_fs];
        let mut pipelines = HashMap::new();
        pipelines.insert(MTLPixelFormat::BGRA8Unorm, Self::build_pipelines(&device, &functions, MTLPixelFormat::BGRA8Unorm)?);
        let sampler = |f: MTLSamplerMinMagFilter| {
            let sd = MTLSamplerDescriptor::new();
            sd.setMagFilter(f);
            sd.setMinFilter(f);
            sd.setSAddressMode(MTLSamplerAddressMode::ClampToEdge);
            sd.setTAddressMode(MTLSamplerAddressMode::ClampToEdge);
            device.newSamplerStateWithDescriptor(&sd).ok_or("newSamplerState failed")
        };
        let frame = FrameTextures { ring: Default::default(), current: None, key: None, nearest: sampler(MTLSamplerMinMagFilter::Nearest)?, linear: sampler(MTLSamplerMinMagFilter::Linear)? };
        Ok(Renderer { device, queue, headroom: 1.0, functions, pipelines, textures: HashMap::new(), slots: Default::default(), slot: 0, frame })
    }

    fn build_pipelines(device: &Device, functions: &[Retained<ProtocolObject<dyn MTLFunction>>; 3], format: MTLPixelFormat) -> Result<Pipelines, String> {
        let [vs, fs, frame_fs] = functions;
        let desc = MTLRenderPipelineDescriptor::new();
        desc.setVertexFunction(Some(vs));
        desc.setFragmentFunction(Some(fs));
        let att = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
        att.setPixelFormat(format);
        att.setBlendingEnabled(true);
        att.setRgbBlendOperation(MTLBlendOperation::Add);
        att.setAlphaBlendOperation(MTLBlendOperation::Add);
        att.setSourceRGBBlendFactor(MTLBlendFactor::One);
        att.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        att.setSourceAlphaBlendFactor(MTLBlendFactor::OneMinusDestinationAlpha);
        att.setDestinationAlphaBlendFactor(MTLBlendFactor::One);
        let make = || device.newRenderPipelineStateWithDescriptor_error(&desc).map_err(|e| e.localizedDescription().to_string());
        let egui = make()?;
        desc.setFragmentFunction(Some(frame_fs));
        let frame = make()?;
        desc.setFragmentFunction(Some(fs));
        att.setBlendingEnabled(false);
        let opaque = make()?;
        Ok(Pipelines { egui, opaque, frame })
    }

    /// The pipeline states for `format`, built on first use.
    fn pipelines_for(&mut self, format: MTLPixelFormat) -> Option<Pipelines> {
        if !self.pipelines.contains_key(&format) {
            match Self::build_pipelines(&self.device, &self.functions, format) {
                Ok(p) => {
                    self.pipelines.insert(format, p);
                }
                Err(e) => {
                    eprintln!("metal: no pipeline for {format:?}: {e}");
                    return None;
                }
            }
        }
        self.pipelines.get(&format).cloned()
    }

    pub fn max_texture_side(&self) -> usize {
        16384
    }

    fn set_texture(&mut self, id: egui::TextureId, delta: &egui::epaint::ImageDelta) {
        let egui::ImageData::Color(image) = &delta.image;
        let [w, h] = image.resolution();
        if w == 0 || h == 0 {
            return;
        }
        // Color32 is #[repr(C)] [u8; 4] in RGBA order: upload the pixels as they are
        let pixels = image.pixels();
        assert_eq!(std::mem::size_of_val(pixels), w * h * 4);
        if delta.pos.is_none() {
            let td = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::RGBA8Unorm, w, h, false) };
            td.setUsage(MTLTextureUsage::ShaderRead);
            let Some(texture) = self.device.newTextureWithDescriptor(&td) else { return };
            let o = delta.options;
            let filter = |f: egui::TextureFilter| match f {
                egui::TextureFilter::Nearest => MTLSamplerMinMagFilter::Nearest,
                egui::TextureFilter::Linear => MTLSamplerMinMagFilter::Linear,
            };
            let wrap = match o.wrap_mode {
                egui::TextureWrapMode::ClampToEdge => MTLSamplerAddressMode::ClampToEdge,
                egui::TextureWrapMode::Repeat => MTLSamplerAddressMode::Repeat,
                egui::TextureWrapMode::MirroredRepeat => MTLSamplerAddressMode::MirrorRepeat,
            };
            let sd = MTLSamplerDescriptor::new();
            sd.setMagFilter(filter(o.magnification));
            sd.setMinFilter(filter(o.minification));
            sd.setSAddressMode(wrap);
            sd.setTAddressMode(wrap);
            let Some(sampler) = self.device.newSamplerStateWithDescriptor(&sd) else { return };
            self.textures.insert(id, EguiTexture { texture, sampler });
        }
        let Some(t) = self.textures.get(&id) else { return };
        let [x, y] = delta.pos.unwrap_or([0, 0]);
        let region = MTLRegion { origin: MTLOrigin { x, y, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } };
        unsafe {
            t.texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::new(pixels.as_ptr() as *mut c_void).unwrap(), w * 4);
        }
    }

    /// Keep textures in sync when a frame is not drawn (minimized window).
    pub fn paint_skipped(&mut self, textures_delta: &egui::TexturesDelta) {
        for (id, deltas) in &textures_delta.set {
            for delta in deltas {
                self.set_texture(*id, delta);
            }
        }
        for id in &textures_delta.free {
            self.textures.remove(id);
        }
    }

    /// Upload the frame into the texture ring if it changed; returns the slot holding it.
    fn upload_frame(&mut self, src: &SharedFrame) -> Option<(usize, bool)> {
        let f = src.lock().unwrap();
        let (w, h) = (f.width as usize, f.height as usize);
        if w == 0 || h == 0 || f.pixels.len() < w * h {
            return None;
        }
        let ft = &mut self.frame;
        if let (Some(cur), Some((w, g))) = (ft.current, &ft.key) {
            if *g == f.generation && std::ptr::eq(w.as_ptr(), Arc::as_ptr(src)) {
                return Some((cur, f.linear));
            }
        }
        // never overwrite a texture a queued frame may still sample: take the next slot
        let idx = ft.current.map_or(0, |c| (c + 1) % IN_FLIGHT);
        let slot = &mut ft.ring[idx];
        if slot.as_ref().is_some_and(|t| !wait_idle(&t.used_by)) {
            *slot = None;
        }
        if slot.as_ref().is_none_or(|t| t.texture.width() != w || t.texture.height() != h) {
            let td = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::BGRA8Unorm, w, h, false) };
            td.setUsage(MTLTextureUsage::ShaderRead);
            let texture = self.device.newTextureWithDescriptor(&td)?;
            *slot = Some(FrameTexture { texture, used_by: None });
        }
        let t = slot.as_ref().unwrap();
        let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } };
        unsafe {
            t.texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::new(f.pixels.as_ptr() as *mut c_void).unwrap(), w * 4);
        }
        ft.current = Some(idx);
        ft.key = Some((Arc::downgrade(src), f.generation));
        Some((idx, f.linear))
    }

    /// Paint one egui frame into `target` (cleared to `clear` first). Returns true when a paint
    /// callback asked to flush (wait for the GPU after commit).
    pub fn paint(
        &mut self,
        cmd: &CommandBuffer,
        target: &Texture,
        clear: [f32; 4],
        primitives: &[egui::ClippedPrimitive],
        textures_delta: &egui::TexturesDelta,
        pixels_per_point: f32,
    ) -> bool {
        for (id, deltas) in &textures_delta.set {
            for delta in deltas {
                self.set_texture(*id, delta);
            }
        }
        let size_px = [target.width() as u32, target.height() as u32];
        let screen = [size_px[0] as f32 / pixels_per_point, size_px[1] as f32 / pixels_per_point];
        let flush = Cell::new(false);
        let Some(pl) = self.pipelines_for(target.pixelFormat()) else { return false };

        // the emulator frame: same mesh as `Painter::image(rect, uv 0..1, WHITE)`
        let frame_meshes: Vec<Option<(egui::Mesh, usize, bool)>> = primitives
            .iter()
            .map(|p| {
                let egui::epaint::Primitive::Callback(cb) = &p.primitive else { return None };
                let fi = cb.callback.downcast_ref::<FrameImage>()?;
                let (slot, linear) = self.upload_frame(&fi.0)?;
                let mut m = egui::Mesh::default();
                m.add_rect_with_uv(cb.rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                Some((m, slot, linear))
            })
            .collect();
        let mesh_at = |i: usize| -> Option<&egui::Mesh> {
            match &primitives[i].primitive {
                egui::epaint::Primitive::Mesh(m) => Some(m),
                _ => frame_meshes[i].as_ref().map(|f| &f.0),
            }
        };

        // all meshes in one vertex + one index buffer, reused across frames (ring of IN_FLIGHT)
        const VSIZE: usize = std::mem::size_of::<egui::epaint::Vertex>();
        const _: () = assert!(VSIZE == 20, "egui Vertex must match EguiVertex (pos, uv, rgba8)");
        let (mut nv, mut ni) = (0, 0);
        let mut offsets = vec![(0, 0); primitives.len()];
        for (i, off) in offsets.iter_mut().enumerate() {
            if let Some(m) = mesh_at(i) {
                *off = (nv * VSIZE, ni * 4);
                nv += m.vertices.len();
                ni += m.indices.len();
            }
        }
        self.slot = (self.slot + 1) % IN_FLIGHT;
        let slot = &mut self.slots[self.slot];
        if !wait_idle(&slot.used_by) {
            (slot.vertices, slot.indices) = (None, None);
        }
        let vbuf = ensure_buffer(&self.device, &mut slot.vertices, nv * VSIZE);
        let ibuf = ensure_buffer(&self.device, &mut slot.indices, ni * 4);
        slot.used_by = Some(cmd.retain());
        if let (Some(vb), Some(ib)) = (&vbuf, &ibuf) {
            let (vp, ip) = (vb.contents().as_ptr() as *mut u8, ib.contents().as_ptr() as *mut u8);
            for (i, &(vo, io)) in offsets.iter().enumerate() {
                if let Some(m) = mesh_at(i) {
                    // SAFETY: egui Vertex is #[repr(C)] {Pos2, Pos2, Color32} (20 bytes, checked
                    // above) and the buffers were sized for every mesh in the pre-pass
                    unsafe {
                        std::ptr::copy_nonoverlapping(m.vertices.as_ptr() as *const u8, vp.add(vo), m.vertices.len() * VSIZE);
                        std::ptr::copy_nonoverlapping(m.indices.as_ptr() as *const u8, ip.add(io), m.indices.len() * 4);
                    }
                }
            }
        }

        let mut first = true;
        let mut encoder: Option<Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>> = None;
        let open = |first: &mut bool| -> Option<Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>> {
            let rp = MTLRenderPassDescriptor::new();
            let att = unsafe { rp.colorAttachments().objectAtIndexedSubscript(0) };
            att.setTexture(Some(target));
            if *first {
                att.setLoadAction(MTLLoadAction::Clear);
                att.setClearColor(MTLClearColor { red: clear[0] as f64, green: clear[1] as f64, blue: clear[2] as f64, alpha: clear[3] as f64 });
            } else {
                att.setLoadAction(MTLLoadAction::Load);
            }
            att.setStoreAction(MTLStoreAction::Store);
            *first = false;
            let e = cmd.renderCommandEncoderWithDescriptor(&rp)?;
            e.setRenderPipelineState(&pl.egui);
            unsafe {
                e.setVertexBuffer_offset_atIndex(vbuf.as_deref(), 0, 0);
                e.setVertexBytes_length_atIndex(NonNull::new(screen.as_ptr() as *mut c_void).unwrap(), 8, 1);
            }
            Some(e)
        };
        let clip_px = |r: egui::Rect| -> Option<MTLScissorRect> {
            let x0 = (r.min.x * pixels_per_point).round().clamp(0.0, size_px[0] as f32) as usize;
            let y0 = (r.min.y * pixels_per_point).round().clamp(0.0, size_px[1] as f32) as usize;
            let x1 = (r.max.x * pixels_per_point).round().clamp(0.0, size_px[0] as f32) as usize;
            let y1 = (r.max.y * pixels_per_point).round().clamp(0.0, size_px[1] as f32) as usize;
            (x1 > x0 && y1 > y0).then_some(MTLScissorRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
        };

        let mut frame_used = false;
        for (i, p) in primitives.iter().enumerate() {
            match &p.primitive {
                egui::epaint::Primitive::Mesh(m) => {
                    let (voff, ioff) = offsets[i];
                    if encoder.is_none() {
                        encoder = open(&mut first);
                    }
                    let (Some(e), Some(scissor), Some(t), Some(ib)) = (&encoder, clip_px(p.clip_rect), self.textures.get(&m.texture_id), &ibuf) else { continue };
                    if m.indices.is_empty() {
                        continue;
                    }
                    unsafe {
                        e.setScissorRect(scissor);
                        e.setVertexBufferOffset_atIndex(voff, 0);
                        e.setFragmentTexture_atIndex(Some(&t.texture), 0);
                        e.setFragmentSamplerState_atIndex(Some(&t.sampler), 0);
                        e.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset(MTLPrimitiveType::Triangle, m.indices.len(), MTLIndexType::UInt32, ib, ioff);
                    }
                }
                egui::epaint::Primitive::Clear(rect) => {
                    if encoder.is_none() {
                        encoder = open(&mut first);
                    }
                    let (Some(e), Some(scissor), Some(t)) = (&encoder, clip_px(p.clip_rect.intersect(*rect)), self.textures.values().next()) else { continue };
                    // two triangles of transparent black (color 0 x any texture = 0), unblended
                    let (a, b) = (rect.min, rect.max);
                    let mut quad = [0u8; 6 * 20];
                    for (k, (x, y)) in [(a.x, a.y), (b.x, a.y), (a.x, b.y), (b.x, a.y), (b.x, b.y), (a.x, b.y)].into_iter().enumerate() {
                        quad[k * 20..k * 20 + 4].copy_from_slice(&x.to_le_bytes());
                        quad[k * 20 + 4..k * 20 + 8].copy_from_slice(&y.to_le_bytes());
                    }
                    unsafe {
                        e.setRenderPipelineState(&pl.opaque);
                        e.setScissorRect(scissor);
                        e.setVertexBytes_length_atIndex(NonNull::new(quad.as_ptr() as *mut c_void).unwrap(), quad.len(), 0);
                        e.setFragmentTexture_atIndex(Some(&t.texture), 0);
                        e.setFragmentSamplerState_atIndex(Some(&t.sampler), 0);
                        e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 6);
                        e.setRenderPipelineState(&pl.egui);
                        e.setVertexBuffer_offset_atIndex(vbuf.as_deref(), 0, 0);
                    }
                }
                egui::epaint::Primitive::Callback(cb) => {
                    if let Some((m, slot, linear)) = &frame_meshes[i] {
                        // drawn inside the egui pass, like the image mesh it replaces
                        let (voff, ioff) = offsets[i];
                        if encoder.is_none() {
                            encoder = open(&mut first);
                        }
                        let (Some(e), Some(scissor), Some(t), Some(ib)) = (&encoder, clip_px(p.clip_rect), self.frame.ring[*slot].as_ref(), &ibuf) else { continue };
                        let sampler = if *linear { &self.frame.linear } else { &self.frame.nearest };
                        unsafe {
                            e.setRenderPipelineState(&pl.frame);
                            e.setScissorRect(scissor);
                            e.setVertexBufferOffset_atIndex(voff, 0);
                            e.setFragmentTexture_atIndex(Some(&t.texture), 0);
                            e.setFragmentSamplerState_atIndex(Some(sampler), 0);
                            e.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset(MTLPrimitiveType::Triangle, m.indices.len(), MTLIndexType::UInt32, ib, ioff);
                            e.setRenderPipelineState(&pl.egui);
                        }
                        frame_used = true;
                        continue;
                    }
                    let Some(c) = cb.callback.downcast_ref::<Callback>() else { continue };
                    if let Some(e) = encoder.take() {
                        e.endEncoding();
                    }
                    if first {
                        // the clear has to happen before a callback draws
                        if let Some(e) = open(&mut first) {
                            e.endEncoding();
                        }
                    }
                    let r = cb.rect;
                    let x = (r.min.x * pixels_per_point).round() as i32;
                    let y = (r.min.y * pixels_per_point).round() as i32;
                    let w = (r.max.x * pixels_per_point).round() as i32 - x;
                    let h = (r.max.y * pixels_per_point).round() as i32 - y;
                    if w > 0 && h > 0 {
                        (c.0)(&CallbackContext { device: &self.device, cmd, target, headroom: self.headroom, rect_px: (x, y, w, h), flush: &flush });
                    }
                }
            }
        }
        if encoder.is_none() && first {
            encoder = open(&mut first);
        }
        if let Some(e) = encoder {
            e.endEncoding();
        }
        if frame_used {
            if let Some(Some(t)) = self.frame.current.map(|c| &mut self.frame.ring[c]) {
                t.used_by = Some(cmd.retain());
            }
        }
        for id in &textures_delta.free {
            self.textures.remove(id);
        }
        flush.get()
    }
}

/// IEEE half bits -> f32.
fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (exp, mant) = ((h >> 10 & 0x1f) as i32, (h & 0x3ff) as f32);
    sign * match exp {
        0 => mant * 2f32.powi(-24),
        31 => {
            if mant == 0.0 {
                f32::INFINITY
            } else {
                0.0
            }
        }
        _ => (1.0 + mant / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// Copy a BGRA8 or RGBA16Float texture into RGBA bytes (call after the command buffer that drew
/// it completed). Float values are clipped to SDR white. Encodes a blit into a new command buffer
/// and waits for it.
pub fn read_texture(renderer: &Renderer, texture: &Texture) -> Option<(usize, usize, Vec<u8>)> {
    let (w, h) = (texture.width(), texture.height());
    let float = texture.pixelFormat() == MTLPixelFormat::RGBA16Float;
    let bpr = w * if float { 8 } else { 4 };
    let buf = renderer.device.newBufferWithLength_options(bpr * h, MTLResourceOptions::StorageModeShared)?;
    let cmd = renderer.queue.commandBuffer()?;
    let blit = cmd.blitCommandEncoder()?;
    unsafe {
        blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
            texture,
            0,
            0,
            MTLOrigin { x: 0, y: 0, z: 0 },
            MTLSize { width: w, height: h, depth: 1 },
            &buf,
            0,
            bpr,
            bpr * h,
        );
    }
    blit.endEncoding();
    cmd.commit();
    cmd.waitUntilCompleted();
    let data = unsafe { std::slice::from_raw_parts(buf.contents().as_ptr() as *const u8, bpr * h) };
    let mut rgba = Vec::with_capacity(w * h * 4);
    if float {
        for px in data.chunks_exact(8) {
            let c = |i: usize| (half_to_f32(u16::from_le_bytes([px[i * 2], px[i * 2 + 1]])).clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba.extend_from_slice(&[c(0), c(1), c(2), 255]);
        }
    } else {
        for px in data.chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    Some((w, h, rgba))
}

/// An offscreen BGRA8 render target (tests).
#[cfg(test)]
pub fn offscreen_target(device: &Device, w: usize, h: usize) -> Option<Retained<Texture>> {
    offscreen_target_with(device, w, h, MTLPixelFormat::BGRA8Unorm)
}

#[cfg(test)]
pub fn offscreen_target_with(device: &Device, w: usize, h: usize, format: MTLPixelFormat) -> Option<Retained<Texture>> {
    let td = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, w, h, false) };
    td.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    device.newTextureWithDescriptor(&td)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paint one egui frame built by `ui_fn` into a fresh target and read it back as RGBA.
    fn render_ui(r: &mut Renderer, ctx: &egui::Context, size: (f32, f32), ppp: f32, ui_fn: impl FnMut(&mut egui::Ui)) -> Vec<u8> {
        let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.0, size.1))), ..Default::default() };
        input.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(ppp), ..Default::default() });
        let mut out = ctx.run_ui(input, ui_fn);
        assert_eq!(out.pixels_per_point, ppp);
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let target = offscreen_target(&r.device, (size.0 * ppp) as usize, (size.1 * ppp) as usize).unwrap();
        let cmd = r.queue.commandBuffer().unwrap();
        r.paint(&cmd, &target, [0.0, 0.0, 0.0, 1.0], &prims, &out.textures_delta, out.pixels_per_point);
        out.textures_delta.clear();
        cmd.commit();
        cmd.waitUntilCompleted();
        read_texture(r, &target).unwrap().2
    }

    /// The direct frame path (FrameImage) draws exactly the pixels of the egui texture path it
    /// replaced (RGBA ColorImage + `Painter::image`), for None (nearest) and Blur (linear).
    #[test]
    fn frame_image_matches_egui_texture_path() {
        let Ok(mut r) = Renderer::new() else {
            eprintln!("SKIPPED: no Metal device");
            return;
        };
        let mut seed = 7u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let screen = (700.0, 560.0);
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(screen.0, screen.1));
        let rects = [
            egui::Rect::from_min_size(egui::pos2(10.0, 8.0), egui::vec2(256.0, 224.0)),
            egui::Rect::from_min_size(egui::pos2(3.0, 5.0), egui::vec2(512.0, 448.0)),
            egui::Rect::from_min_size(egui::pos2(11.3, 7.9), egui::vec2(300.7, 263.3)),
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(700.0, 560.0)),
            egui::Rect::from_min_size(egui::pos2(-20.5, 40.25), egui::vec2(611.1, 530.6)),
        ];
        let mut cases = 0;
        for (fw, fh) in [(256usize, 224usize), (512, 448), (602, 239)] {
            let pixels: Vec<u32> = (0..fw * fh).map(|_| rnd() & 0xffffff).collect();
            let rgba: Vec<u8> = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
            for linear in [false, true] {
                let shared: SharedFrame = Arc::new(Mutex::new(FrameData { pixels: pixels.clone(), width: fw as u32, height: fh as u32, linear, generation: 1 }));
                for ppp in [1.0f32, 2.0] {
                    for (ri, &rect) in rects.iter().enumerate() {
                        let clip = if ri == 4 { egui::Rect::from_min_max(egui::pos2(30.0, 20.0), egui::pos2(650.0, 500.0)) } else { full };
                        let opts = if linear { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
                        let ctx = egui::Context::default();
                        let mut handle = None;
                        let old = render_ui(&mut r, &ctx, screen, ppp, |ui| {
                            let t = handle.get_or_insert_with(|| ui.ctx().load_texture("frame", egui::ColorImage::from_rgba_unmultiplied([fw, fh], &rgba), opts));
                            let painter = ui.painter().with_clip_rect(clip);
                            painter.rect_filled(full, 0.0, egui::Color32::BLACK);
                            painter.image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        });
                        let ctx = egui::Context::default();
                        let new = render_ui(&mut r, &ctx, screen, ppp, |ui| {
                            let painter = ui.painter().with_clip_rect(clip);
                            painter.rect_filled(full, 0.0, egui::Color32::BLACK);
                            painter.add(egui::PaintCallback { rect, callback: Arc::new(FrameImage(shared.clone())) });
                        });
                        let diff = old.iter().zip(&new).filter(|(a, b)| a != b).count();
                        assert!(diff == 0 && old.len() == new.len(), "frame {fw}x{fh} linear={linear} ppp={ppp} rect#{ri}: {diff} differing bytes");
                        assert!(new.chunks(4).any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0), "frame not drawn");
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 60);
    }

    /// A new generation is uploaded into another ring texture; an unchanged one is not re-uploaded.
    #[test]
    fn frame_image_uploads_new_generations() {
        let Ok(mut r) = Renderer::new() else {
            eprintln!("SKIPPED: no Metal device");
            return;
        };
        let screen = (64.0, 32.0);
        let shared: SharedFrame = Arc::new(Mutex::new(FrameData { pixels: vec![0x00ff0000; 4 * 2], width: 4, height: 2, linear: false, generation: 1 }));
        let draw = |r: &mut Renderer| {
            let ctx = egui::Context::default();
            render_ui(r, &ctx, screen, 1.0, |ui| {
                ui.painter().add(egui::PaintCallback { rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 32.0)), callback: Arc::new(FrameImage(shared.clone())) });
            })
        };
        let px = draw(&mut r);
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        let slot = r.frame.current;
        let _ = draw(&mut r);
        assert_eq!(r.frame.current, slot, "same generation must not re-upload");
        {
            let mut f = shared.lock().unwrap();
            f.pixels.fill(0x000000ff);
            f.generation += 1;
        }
        let px = draw(&mut r);
        assert_eq!(&px[..4], &[0, 0, 255, 255]);
        assert_ne!(r.frame.current, slot);
    }

    /// With HDR output the drawable is RGBA16Float: egui and the direct frame path draw the same
    /// image there as in the BGRA8 drawable, and callbacks are told the headroom.
    #[test]
    fn float_target_matches_bgra8() {
        let Ok(mut r) = Renderer::new() else {
            eprintln!("SKIPPED: no Metal device");
            return;
        };
        let shared: SharedFrame = Arc::new(Mutex::new(FrameData { pixels: (0..16 * 8).map(|i| (i * 0x030507) & 0xffffff).collect(), width: 16, height: 8, linear: true, generation: 1 }));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut images = Vec::new();
        for (format, headroom) in [(MTLPixelFormat::BGRA8Unorm, 1.0f32), (MTLPixelFormat::RGBA16Float, 2.5)] {
            let ctx = egui::Context::default();
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0))), ..Default::default() };
            let seen2 = seen.clone();
            let mut out = ctx.run_ui(input, |ui| {
                let p = ui.painter();
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(60.0, 40.0)), 0.0, egui::Color32::from_rgb(255, 128, 0));
                p.add(egui::PaintCallback { rect: egui::Rect::from_min_max(egui::pos2(70.0, 5.0), egui::pos2(190.0, 55.0)), callback: Arc::new(FrameImage(shared.clone())) });
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(100.0, 30.0), egui::pos2(150.0, 90.0)), 4.0, egui::Color32::from_rgba_unmultiplied(0, 0, 255, 128));
                p.text(egui::pos2(10.0, 60.0), egui::Align2::LEFT_TOP, "bsnes", egui::FontId::proportional(20.0), egui::Color32::WHITE);
                let seen3 = seen2.clone();
                p.add(egui::PaintCallback { rect: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(4.0, 4.0)), callback: Arc::new(Callback::new(move |c| seen3.lock().unwrap().push((c.target.pixelFormat(), c.headroom)))) });
            });
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            let target = offscreen_target_with(&r.device, 200, 100, format).unwrap();
            let cmd = r.queue.commandBuffer().unwrap();
            r.headroom = headroom;
            r.paint(&cmd, &target, [0.0, 0.0, 0.0, 1.0], &prims, &out.textures_delta, 1.0);
            out.textures_delta.clear();
            cmd.commit();
            cmd.waitUntilCompleted();
            images.push(read_texture(&r, &target).unwrap().2);
        }
        assert_eq!(*seen.lock().unwrap(), vec![(MTLPixelFormat::BGRA8Unorm, 1.0), (MTLPixelFormat::RGBA16Float, 2.5)]);
        assert!(images[0].chunks(4).filter(|p| p[0] > 0 || p[2] > 0).count() > 2000, "nothing drawn");
        let worst = images[0].iter().zip(&images[1]).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 1, "float drawable differs from BGRA8 by {worst} levels");
    }

    /// egui output painted by the Metal renderer: a filled rect and text land where egui put them.
    #[test]
    fn paints_egui_output() {
        let Ok(mut r) = Renderer::new() else {
            eprintln!("SKIPPED: no Metal device");
            return;
        };
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(60.0, 40.0)), 0.0, egui::Color32::from_rgb(255, 0, 0));
            ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(150.0, 90.0)), 0.0, egui::Color32::from_rgba_unmultiplied(0, 0, 255, 128));
            ui.painter().text(egui::pos2(10.0, 60.0), egui::Align2::LEFT_TOP, "bsnes", egui::FontId::proportional(20.0), egui::Color32::WHITE);
        });
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let target = offscreen_target(&r.device, 200, 100).unwrap();
        let cmd = r.queue.commandBuffer().unwrap();
        // a callback fills its rect green (stands in for the emulator frame)
        let mut prims = prims;
        let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c2 = called.clone();
        prims.push(egui::ClippedPrimitive {
            clip_rect: egui::Rect::EVERYTHING,
            primitive: egui::epaint::Primitive::Callback(egui::PaintCallback {
                rect: egui::Rect::from_min_max(egui::pos2(160.0, 0.0), egui::pos2(200.0, 20.0)),
                callback: std::sync::Arc::new(Callback::new(move |c| {
                    assert_eq!(c.rect_px, (160, 0, 40, 20));
                    c2.store(true, std::sync::atomic::Ordering::SeqCst);
                    let rp = MTLRenderPassDescriptor::new();
                    let att = unsafe { rp.colorAttachments().objectAtIndexedSubscript(0) };
                    att.setTexture(Some(c.target));
                    att.setLoadAction(MTLLoadAction::Load);
                    att.setStoreAction(MTLStoreAction::Store);
                    let e = c.cmd.renderCommandEncoderWithDescriptor(&rp).unwrap();
                    e.endEncoding();
                })),
            }),
        });
        r.paint(&cmd, &target, [0.0, 0.0, 0.0, 1.0], &prims, &out.textures_delta, 1.0);
        out.textures_delta.clear();
        cmd.commit();
        cmd.waitUntilCompleted();
        assert!(called.load(std::sync::atomic::Ordering::SeqCst));
        let (w, _h, px) = read_texture(&r, &target).unwrap();
        let at = |x: usize, y: usize| [px[(y * w + x) * 4], px[(y * w + x) * 4 + 1], px[(y * w + x) * 4 + 2]];
        assert_eq!(at(30, 20), [255, 0, 0]);
        assert_eq!(at(5, 5), [0, 0, 0]);
        // premultiplied half-transparent blue over black
        let b = at(120, 70);
        assert!(b[0] == 0 && b[1] == 0 && (126..=129).contains(&b[2]), "{:?}", b);
        // text drew some bright pixels in its area
        let bright = (60..85).flat_map(|y| (10..70).map(move |x| (x, y))).filter(|&(x, y)| at(x, y)[0] > 200).count();
        assert!(bright > 20, "text pixels: {}", bright);
    }
}
