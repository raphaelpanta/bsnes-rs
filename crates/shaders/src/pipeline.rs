//! Port of ruby/video/opengl (the OpenGL 3.2 core driver) to Metal: multi-pass rendering into
//! per-pass textures, history frames, pixmaps, and the final output pass.
//!
//! Coordinate conventions: every pass texture holds exactly the rows the GL driver's FBO texture
//! would hold, in the same memory order (row 0 = GL's bottom row = Metal's top row). Pass vertex
//! shaders are compiled with clip-space Y negated, so GL's "bottom" (-1) lands on Metal's row 0;
//! `gl_FragCoord`, derivatives and texture coordinates then match GL exactly. The output pass
//! (ruby's built-in output vertex shader, which already flips for the window) is compiled
//! without the negation and draws into the caller's top-left-origin target.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::Message;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBuffer, MTLClearColor, MTLColorWriteMask, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
    MTLCompileOptions, MTLDevice, MTLFunction, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat,
    MTLPrimitiveType, MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLRenderPipelineState, MTLResourceOptions, MTLSamplerAddressMode,
    MTLSamplerBorderColor, MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerMipFilter,
    MTLSamplerState, MTLScissorRect, MTLSize, MTLStorageMode, MTLStoreAction, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage, MTLViewport,
};

use crate::manifest::{gl as e, Manifest, Scale};
use crate::package::ShaderPackage;
use crate::shaders::{OPENGL_FRAGMENT_SHADER, OPENGL_OUTPUT_VERTEX_SHADER, OPENGL_VERTEX_SHADER};
use crate::translate::{self, Interface, Stage, StageCode, UniformKind, UNIFORM_BUFFER};

/// Which shader to use (ruby `setShader(pathname)`).
#[derive(Clone, Debug)]
pub enum ShaderChoice {
    /// Built-in default program with `GL_NEAREST`.
    None,
    /// Built-in default program with `GL_LINEAR`.
    Blur,
    /// A `.shader` package.
    Package(ShaderPackage),
}

type Device = ProtocolObject<dyn MTLDevice>;
type Texture = ProtocolObject<dyn MTLTexture>;
type Pso = ProtocolObject<dyn MTLRenderPipelineState>;
type Function = ProtocolObject<dyn MTLFunction>;
type Sampler = ProtocolObject<dyn MTLSamplerState>;

// ---------------------------------------------------------------------------------------------
// Formats

fn is_integer(format: u32) -> bool {
    format == e::R32I || format == e::R32UI
}

/// Metal storage for a GL internal format (`glrFormat` values).
fn metal_format(format: u32) -> MTLPixelFormat {
    match format {
        e::R32I => MTLPixelFormat::R32Sint,
        e::R32UI => MTLPixelFormat::R32Uint,
        e::RGB10_A2 => MTLPixelFormat::RGB10A2Unorm,
        e::RGBA12 | e::RGBA16 => MTLPixelFormat::RGBA16Unorm,
        e::RGBA16F => MTLPixelFormat::RGBA16Float,
        e::RGBA32F => MTLPixelFormat::RGBA32Float,
        // GL_RGBA8 (and anything ruby maps to it). BGRA matches ruby's upload byte order.
        _ => MTLPixelFormat::BGRA8Unorm,
    }
}

fn bytes_per_pixel(format: u32) -> usize {
    match format {
        e::RGBA12 | e::RGBA16 | e::RGBA16F => 8,
        e::RGBA32F => 16,
        _ => 4,
    }
}

/// f32 -> IEEE half bits, round to nearest even.
fn f32_to_f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32;
    let mant = x & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = mant | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = m >> shift;
        let rem = m & ((1 << shift) - 1);
        let mid = 1 << (shift - 1);
        let round = rem > mid || (rem == mid && half & 1 == 1);
        return sign | (half + round as u32) as u16;
    }
    let half = ((e as u32) << 10) | (mant >> 13);
    let rem = mant & 0x1fff;
    let round = rem > 0x1000 || (rem == 0x1000 && half & 1 == 1);
    sign | (half + round as u32) as u16
}

/// GL pixel transfer: `pixels` are 32-bit words in the external format/type ruby derives from
/// `upload` (`getFormat`/`getType`), stored into a texture of internal format `internal`.
/// Returns tightly packed rows for the Metal format of `internal`. Invalid GL combinations
/// (normalized data into an integer texture and vice versa) leave zeros, like the unspecified
/// contents of the failed GL upload.
fn convert_pixels(pixels: &[u32], width: u32, height: u32, pitch: u32, upload: u32, internal: u32) -> Vec<u8> {
    let bpp = bytes_per_pixel(internal);
    let mut out = vec![0u8; width as usize * height as usize * bpp];
    if is_integer(upload) != is_integer(internal) {
        return out;
    }
    let mut o = 0;
    for y in 0..height as usize {
        let row = &pixels[y * pitch as usize..y * pitch as usize + width as usize];
        for &px in row {
            let dst = &mut out[o..o + bpp];
            o += bpp;
            if is_integer(internal) {
                dst.copy_from_slice(&px.to_le_bytes());
                continue;
            }
            // decode to r, g, b, a in [0, 1]
            let rgba = if upload == e::RGB10_A2 {
                // GL_BGRA + GL_UNSIGNED_INT_2_10_10_10_REV: B in bits 0..9, G 10..19, R 20..29, A 30..31
                [
                    ((px >> 20) & 0x3ff) as f32 / 1023.0,
                    ((px >> 10) & 0x3ff) as f32 / 1023.0,
                    (px & 0x3ff) as f32 / 1023.0,
                    (px >> 30) as f32 / 3.0,
                ]
            } else {
                // GL_BGRA + GL_UNSIGNED_INT_8_8_8_8_REV: 0xAARRGGBB
                [
                    ((px >> 16) & 0xff) as f32 / 255.0,
                    ((px >> 8) & 0xff) as f32 / 255.0,
                    (px & 0xff) as f32 / 255.0,
                    (px >> 24) as f32 / 255.0,
                ]
            };
            let q = |v: f32, max: f32| (v * max).round() as u32;
            match internal {
                e::RGB10_A2 => {
                    let w = q(rgba[0], 1023.0) | q(rgba[1], 1023.0) << 10 | q(rgba[2], 1023.0) << 20 | q(rgba[3], 3.0) << 30;
                    dst.copy_from_slice(&w.to_le_bytes());
                }
                e::RGBA12 | e::RGBA16 => {
                    for c in 0..4 {
                        dst[c * 2..c * 2 + 2].copy_from_slice(&(q(rgba[c], 65535.0) as u16).to_le_bytes());
                    }
                }
                e::RGBA16F => {
                    for c in 0..4 {
                        dst[c * 2..c * 2 + 2].copy_from_slice(&f32_to_f16(rgba[c]).to_le_bytes());
                    }
                }
                e::RGBA32F => {
                    for c in 0..4 {
                        dst[c * 4..c * 4 + 4].copy_from_slice(&rgba[c].to_le_bytes());
                    }
                }
                _ => {
                    // BGRA8Unorm
                    dst.copy_from_slice(&[q(rgba[2], 255.0) as u8, q(rgba[1], 255.0) as u8, q(rgba[0], 255.0) as u8, q(rgba[3], 255.0) as u8]);
                }
            }
        }
    }
    out
}

fn new_texture(device: &Device, format: u32, width: u32, height: u32, render_target: bool) -> Result<Retained<Texture>, String> {
    // SAFETY: plain descriptor construction with valid arguments.
    let desc = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            metal_format(format),
            width.max(1) as usize,
            height.max(1) as usize,
            false,
        )
    };
    let mut usage = MTLTextureUsage::ShaderRead;
    if render_target {
        usage |= MTLTextureUsage::RenderTarget;
    }
    desc.setUsage(usage);
    desc.setStorageMode(MTLStorageMode::Private);
    device
        .newTextureWithDescriptor(&desc)
        .ok_or_else(|| format!("Metal: failed to create a {width}x{height} texture"))
}

/// A shared-storage texture filled once from the CPU (pixmaps, placeholders).
fn new_static_texture(device: &Device, format: u32, width: u32, height: u32, bytes: &[u8]) -> Result<Retained<Texture>, String> {
    // SAFETY: plain descriptor construction with valid arguments.
    let desc = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            metal_format(format),
            width as usize,
            height as usize,
            false,
        )
    };
    desc.setUsage(MTLTextureUsage::ShaderRead);
    desc.setStorageMode(MTLStorageMode::Shared);
    let texture = device
        .newTextureWithDescriptor(&desc)
        .ok_or_else(|| format!("Metal: failed to create a {width}x{height} texture"))?;
    let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: width as usize, height: height as usize, depth: 1 } };
    let bpr = width as usize * bytes_per_pixel(format);
    assert!(bytes.len() >= bpr * height as usize);
    // SAFETY: `bytes` holds `height` rows of `bpr` bytes; the texture is not in use by the GPU.
    unsafe {
        texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, NonNull::new(bytes.as_ptr() as *mut c_void).unwrap(), bpr);
    }
    Ok(texture)
}

// ---------------------------------------------------------------------------------------------
// Programs

/// Reflection kept per stage (the MSL text itself is dropped after compilation).
struct StageMeta {
    uniforms: HashMap<String, translate::UniformSlot>,
    uniform_size: usize,
    samplers: Vec<translate::SamplerSlot>,
}

impl From<&StageCode> for StageMeta {
    fn from(c: &StageCode) -> Self {
        StageMeta { uniforms: c.uniforms.clone(), uniform_size: c.uniform_size, samplers: c.samplers.clone() }
    }
}

/// Metal's per-stage limit on sampler states.
const MAX_SAMPLERS: u32 = 16;

fn compile_function(device: &Device, code: &StageCode, label: &str) -> Result<Retained<Function>, String> {
    let used: u32 = code.samplers.iter().map(|s| s.count.max(1)).sum();
    if used > MAX_SAMPLERS {
        return Err(format!("{label}: uses {used} samplers (Metal allows {MAX_SAMPLERS} per stage)"));
    }
    let options = MTLCompileOptions::new();
    let library: Retained<ProtocolObject<dyn MTLLibrary>> = device
        .newLibraryWithSource_options_error(&NSString::from_str(&code.msl), Some(&options))
        .map_err(|err| format!("Metal shader compiler error in {label}:\n{}", err.localizedDescription()))?;
    library
        .newFunctionWithName(&NSString::from_str(&code.entry))
        .ok_or_else(|| format!("{label}: entry point {} missing", code.entry))
}

fn new_pso(device: &Device, vertex: &Function, fragment: &Function, format: MTLPixelFormat, mask: MTLColorWriteMask, label: &str) -> Result<Retained<Pso>, String> {
    let desc = MTLRenderPipelineDescriptor::new();
    desc.setVertexFunction(Some(vertex));
    desc.setFragmentFunction(Some(fragment));
    // SAFETY: index 0 is always valid.
    let attachment = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
    attachment.setPixelFormat(format);
    attachment.setWriteMask(mask);
    device
        .newRenderPipelineStateWithDescriptor_error(&desc)
        .map_err(|err| format!("Metal pipeline error ({label}):\n{}", err.localizedDescription()))
}

/// A vertex + fragment pair (ruby `OpenGLSurface` program).
struct Program {
    vertex: Retained<Function>,
    fragment: Retained<Function>,
    vs: StageMeta,
    fs: StageMeta,
}

impl Program {
    fn new(device: &Device, vs: (&str, &str), fs: (&str, &str), flip_y: bool) -> Result<Program, String> {
        let mut interface = Interface::default();
        let v = translate::translate(vs.1, Stage::Vertex, vs.0, &mut interface, flip_y)?;
        let f = translate::translate(fs.1, Stage::Fragment, fs.0, &mut interface, flip_y)?;
        Ok(Program {
            vertex: compile_function(device, &v, vs.0)?,
            fragment: compile_function(device, &f, fs.0)?,
            vs: StageMeta::from(&v),
            fs: StageMeta::from(&f),
        })
    }
}

/// Uniform values for one draw, written into each stage's std140 block by name (ruby's
/// `glrUniform*` by name; names a stage lacks are ignored, as GL ignores location -1).
#[derive(Default)]
struct Uniforms {
    ints: Vec<(String, i32)>,
    vec4s: Vec<(String, [f32; 4])>,
    mat4s: Vec<(String, [f32; 16])>,
    vertex_scale: [f32; 2],
}

impl Uniforms {
    fn int(&mut self, name: impl Into<String>, v: i32) {
        self.ints.push((name.into(), v));
    }
    fn vec4(&mut self, name: impl Into<String>, v: [f32; 4]) {
        self.vec4s.push((name.into(), v));
    }
    fn size(&mut self, name: impl Into<String>, w: u32, h: u32) {
        let (w, h) = (w as f32, h as f32);
        self.vec4s.push((name.into(), [w, h, 1.0 / w, 1.0 / h]));
    }

    /// `OpenGLSurface::render` matrices and the `vertex` attribute scale for a `u` x `v` viewport.
    fn viewport(&mut self, u: u32, v: u32) {
        let (u, v) = (u as f32, v as f32);
        #[rustfmt::skip]
        let model_view: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ];
        #[rustfmt::skip]
        let projection: [f32; 16] = [
            2.0 / u, 0.0,     0.0,  0.0,
            0.0,     2.0 / v, 0.0,  0.0,
            0.0,     0.0,    -1.0,  0.0,
           -1.0,    -1.0,     0.0,  1.0,
        ];
        let mut mvp = [0f32; 16];
        matrix_multiply(&mut mvp, &model_view, 4, 4, &projection, 4, 4);
        self.mat4s.push(("modelView".into(), model_view));
        self.mat4s.push(("projection".into(), projection));
        self.mat4s.push(("modelViewProjection".into(), mvp));
        self.vertex_scale = [u, v];
    }

    fn block(&self, stage: &StageMeta) -> Vec<u8> {
        let mut data = vec![0u8; stage.uniform_size];
        let mut put = |offset: u32, bytes: &[u8]| {
            let o = offset as usize;
            if o + bytes.len() <= data.len() {
                data[o..o + bytes.len()].copy_from_slice(bytes);
            }
        };
        for (name, v) in &self.ints {
            if let Some(s) = stage.uniforms.get(name) {
                if s.kind == UniformKind::Int {
                    put(s.offset, &v.to_le_bytes());
                }
            }
        }
        for (name, v) in &self.vec4s {
            if let Some(s) = stage.uniforms.get(name) {
                if s.kind == UniformKind::Vec4 {
                    let b: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
                    put(s.offset, &b);
                }
            }
        }
        for (name, m) in &self.mat4s {
            if let Some(s) = stage.uniforms.get(name) {
                if let UniformKind::Mat4 { stride } = s.kind {
                    // glUniformMatrix4fv(transpose = false): the array is column-major.
                    for col in 0..4 {
                        let b: Vec<u8> = m[col * 4..col * 4 + 4].iter().flat_map(|f| f.to_le_bytes()).collect();
                        put(s.offset + col as u32 * stride, &b);
                    }
                }
            }
        }
        if let Some(s) = stage.uniforms.get(translate::VERTEX_SCALE_UNIFORM) {
            let b: Vec<u8> = self.vertex_scale.iter().flat_map(|f| f.to_le_bytes()).collect();
            put(s.offset, &b);
        }
        data
    }
}

/// nall `MatrixMultiply` (row-major).
fn matrix_multiply(out: &mut [f32], x: &[f32], xrows: usize, xcols: usize, y: &[f32], yrows: usize, ycols: usize) {
    if xcols != yrows {
        return;
    }
    let mut i = 0;
    for r in 0..xrows {
        for c in 0..ycols {
            let mut sum = 0.0;
            for z in 0..xcols {
                sum += x[r * xcols + z] * y[z * ycols + c];
            }
            out[i] = sum;
            i += 1;
        }
    }
}

/// A texture as bound to a GL texture unit: the texture plus the filter/wrap parameters ruby set
/// on it for this draw.
#[derive(Clone, Copy)]
struct Unit<'a> {
    texture: &'a Texture,
    filter: u32,
    wrap: u32,
    integer: bool,
}

/// Unit counts of one draw: history frames, sources, pixmaps (ruby's aid / bid / cid ranges).
#[derive(Clone, Copy)]
struct UnitLayout {
    history: usize,
    sources: usize,
    pixmaps: usize,
}

impl UnitLayout {
    /// GL texture unit a sampler uniform element refers to: ruby sets `history[i]`,
    /// `source[i]` and `pixmap[i]` (when the shader declares them as arrays); every other
    /// sampler keeps its default value 0, i.e. unit 0.
    fn unit(&self, name: &str, is_array: bool, i: usize) -> usize {
        if !is_array {
            return 0;
        }
        match name {
            "history" if i < self.history => i,
            "source" if i < self.sources => self.history + i,
            "pixmap" if i < self.pixmaps => self.history + self.sources + i,
            _ => 0,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pipeline

/// A texture with ruby's sampling parameters (`OpenGLTexture`).
struct Tex {
    texture: Option<Retained<Texture>>,
    width: u32,
    height: u32,
    format: u32,
    filter: u32,
    wrap: u32,
}

/// `OpenGLProgram`: one manifest pass.
struct Pass {
    program: Program,
    pso: Retained<Pso>,
    target: Tex,
    phase: u32,
    modulo: u32,
    width: Scale,
    height: Scale,
    pixmaps: Vec<Tex>,
}

/// Output-pass pipeline states for one target pixel format.
struct OutputPso {
    clear: Retained<Pso>,
    output: Retained<Pso>,
}

/// The shader pipeline (ruby `OpenGL` object) on Metal.
pub struct Pipeline {
    device: Retained<Device>,
    output: Program,
    clear: Program,
    output_psos: HashMap<MTLPixelFormat, OutputPso>,
    samplers: HashMap<(u32, u32), Retained<Sampler>>,
    /// Bound for history frames that were never uploaded (GL: incomplete texture, (0, 0, 0, 1)).
    placeholder: Retained<Texture>,
    input: Tex,
    output_width: Scale,
    output_height: Scale,
    passes: Vec<Pass>,
    history: VecDeque<Tex>,
    /// Frame upload buffers, reused round-robin instead of allocated per frame.
    staging: [Staging; STAGING_SLOTS],
    staging_next: usize,
    /// `displayInfo` uniform: x = brightest displayable value relative to SDR white.
    display: [f32; 4],
}

/// Upload buffers in rotation: frames the CPU may queue ahead of the GPU.
const STAGING_SLOTS: usize = 3;

#[derive(Default)]
struct Staging {
    buffer: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    /// the command buffer whose blit last read `buffer`
    used_by: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}

impl Staging {
    /// A shared buffer of at least `len` bytes that no pending GPU work reads: waits for the
    /// last committed user, and takes a new buffer if that user was never committed.
    fn acquire(&mut self, device: &Device, cmd: &ProtocolObject<dyn MTLCommandBuffer>, len: usize) -> Option<Retained<ProtocolObject<dyn MTLBuffer>>> {
        if let Some(c) = self.used_by.take() {
            match c.status() {
                MTLCommandBufferStatus::NotEnqueued => self.buffer = None,
                MTLCommandBufferStatus::Enqueued | MTLCommandBufferStatus::Committed | MTLCommandBufferStatus::Scheduled => c.waitUntilCompleted(),
                _ => {}
            }
        }
        if self.buffer.as_ref().is_none_or(|b| b.length() < len) {
            self.buffer = device.newBufferWithLength_options(len.max(16), MTLResourceOptions::StorageModeShared | MTLResourceOptions::CPUCacheModeWriteCombined);
        }
        self.used_by = Some(cmd.retain());
        self.buffer.clone()
    }
}

// SAFETY: Metal devices, pipeline states, sampler states, functions and textures are
// thread-safe objects (Apple: "MTLDevice ... and resources can be used from multiple threads").
// Between calls the Pipeline only keeps command buffers it already encoded into (to query their
// status / wait for them before reusing upload buffers, both thread-safe), and `render` takes
// `&mut self`, so moving it to another thread (e.g. inside an Arc<Mutex<..>>) is sound.
unsafe impl Send for Pipeline {}

/// Clear program: black, opaque, over the whole viewport (scissored to the output area).
const CLEAR_VERTEX_SHADER: &str = r#"
  #version 150
  void main() {
    gl_Position = vec4(float(gl_VertexID & 1) * 2.0 - 1.0, float(gl_VertexID >> 1) * 2.0 - 1.0, 0.0, 1.0);
  }
"#;
const CLEAR_FRAGMENT_SHADER: &str = r#"
  #version 150
  out vec4 fragColor;
  void main() {
    fragColor = vec4(0.0, 0.0, 0.0, 1.0);
  }
"#;

impl Pipeline {
    /// `OpenGL::initialize` + `OpenGL::setShader`: translates and compiles every program.
    pub fn new(device: &ProtocolObject<dyn MTLDevice>, choice: ShaderChoice) -> Result<Pipeline, String> {
        let device: Retained<Device> = device.retain();
        let output = Program::new(
            &device,
            ("output vertex shader", OPENGL_OUTPUT_VERTEX_SHADER),
            ("default fragment shader", OPENGL_FRAGMENT_SHADER),
            false,
        )?;
        let clear = Program::new(&device, ("clear vertex shader", CLEAR_VERTEX_SHADER), ("clear fragment shader", CLEAR_FRAGMENT_SHADER), false)?;

        let manifest = match &choice {
            ShaderChoice::None => Manifest { input_filter: e::NEAREST, ..Manifest::default() },
            ShaderChoice::Blur => Manifest::default(),
            ShaderChoice::Package(p) => p.manifest.clone(),
        };

        let mut passes = Vec::new();
        if let ShaderChoice::Package(package) = &choice {
            for (index, desc) in manifest.programs.iter().enumerate() {
                let pass = Self::bind_program(&device, package, &manifest, index)
                    .map_err(|err| format!("{} program #{} ({}): {}", package.name, index, desc.fragment, err))?;
                passes.push(pass);
            }
        }

        let placeholder = new_static_texture(&device, e::RGBA8, 1, 1, &[0, 0, 0, 255])?;
        let input = Tex {
            texture: None,
            width: 0,
            height: 0,
            format: manifest.input_format,
            filter: manifest.input_filter,
            wrap: manifest.input_wrap,
        };
        let history = (0..manifest.history)
            .map(|_| Tex { texture: None, width: 0, height: 0, ..input })
            .collect();

        Ok(Pipeline {
            device,
            output,
            clear,
            output_psos: HashMap::new(),
            samplers: HashMap::new(),
            placeholder,
            input,
            output_width: manifest.output_width,
            output_height: manifest.output_height,
            passes,
            history,
            staging: Default::default(),
            staging_next: 0,
            display: [1.0, 0.0, 0.0, 0.0],
        })
    }

    /// `OpenGLProgram::bind`.
    fn bind_program(device: &Device, package: &ShaderPackage, manifest: &Manifest, index: usize) -> Result<Pass, String> {
        let desc = &manifest.programs[index];
        if package.source(&desc.geometry).is_some() {
            return Err(format!("geometry shader {} is not supported on Metal", desc.geometry));
        }
        let fix = |name: &str| package.source(name).map(|s| crate::compat::fix_source(&package.name, name, s));
        let vs = fix(&desc.vertex);
        let fs = fix(&desc.fragment);
        let vs = match &vs {
            Some(s) => (desc.vertex.as_str(), s.as_str()),
            None => ("default vertex shader", OPENGL_VERTEX_SHADER),
        };
        let fs = match &fs {
            Some(s) => (desc.fragment.as_str(), s.as_str()),
            None => ("default fragment shader", OPENGL_FRAGMENT_SHADER),
        };
        let program = Program::new(device, vs, fs, true)?;
        let pso = new_pso(device, &program.vertex, &program.fragment, metal_format(desc.format), MTLColorWriteMask::All, fs.0)?;

        let mut pixmaps = Vec::new();
        for leaf in &desc.pixmaps {
            let Some(image) = package.image(&leaf.file) else { continue };
            let format = leaf.format.unwrap_or(desc.format);
            // ruby uploads the image with the *program's* format/type.
            let bytes = convert_pixels(&image.pixels, image.width, image.height, image.width, desc.format, format);
            let texture = new_static_texture(device, format, image.width, image.height, &bytes)?;
            pixmaps.push(Tex {
                texture: Some(texture),
                width: image.width,
                height: image.height,
                format,
                filter: leaf.filter.unwrap_or(desc.filter),
                wrap: leaf.wrap.unwrap_or(desc.wrap),
            });
        }

        Ok(Pass {
            program,
            pso,
            target: Tex { texture: None, width: 0, height: 0, format: desc.format, filter: desc.filter, wrap: desc.wrap },
            phase: 0,
            modulo: desc.modulo,
            width: desc.width,
            height: desc.height,
            pixmaps,
        })
    }

    /// Current render-target size of every pass (0x0 before the first `render`).
    pub fn pass_sizes(&self) -> Vec<(u32, u32)> {
        self.passes.iter().map(|p| (p.target.width, p.target.height)).collect()
    }

    /// Describe the display the output target is shown on. `headroom` is the brightest value the
    /// target can show relative to SDR white: 1.0 for an SDR target (the default), more for a
    /// floating-point target on an extended-dynamic-range display. Every program can read it as
    /// `uniform vec4 displayInfo` (x = headroom; y, z, w reserved, 0).
    pub fn set_display(&mut self, headroom: f32) {
        self.display = [if headroom.is_finite() { headroom.max(1.0) } else { 1.0 }, 0.0, 0.0, 0.0];
    }

    /// Number of history frames the package requested (`input/history`).
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    fn sampler(&mut self, filter: u32, wrap: u32, integer: bool) -> Retained<Sampler> {
        // Integer textures cannot be filtered linearly on Metal (GL would treat the texture as
        // incomplete).
        let filter = if integer { e::NEAREST } else { filter };
        let device = &self.device;
        self.samplers
            .entry((filter, wrap))
            .or_insert_with(|| {
                let desc = MTLSamplerDescriptor::new();
                let f = if filter == e::NEAREST { MTLSamplerMinMagFilter::Nearest } else { MTLSamplerMinMagFilter::Linear };
                desc.setMinFilter(f);
                desc.setMagFilter(f);
                desc.setMipFilter(MTLSamplerMipFilter::NotMipmapped);
                let a = match wrap {
                    e::CLAMP_TO_EDGE => MTLSamplerAddressMode::ClampToEdge,
                    e::REPEAT => MTLSamplerAddressMode::Repeat,
                    _ => MTLSamplerAddressMode::ClampToBorderColor,
                };
                desc.setSAddressMode(a);
                desc.setTAddressMode(a);
                desc.setRAddressMode(a);
                // GL's default border color is (0, 0, 0, 0).
                desc.setBorderColor(MTLSamplerBorderColor::TransparentBlack);
                device.newSamplerStateWithDescriptor(&desc).expect("Metal: failed to create a sampler state")
            })
            .clone()
    }

    fn output_pso(&mut self, format: MTLPixelFormat) -> Result<&OutputPso, String> {
        if !self.output_psos.contains_key(&format) {
            let rgb = MTLColorWriteMask::Red | MTLColorWriteMask::Green | MTLColorWriteMask::Blue;
            let output = new_pso(&self.device, &self.output.vertex, &self.output.fragment, format, rgb, "output")?;
            let clear = new_pso(&self.device, &self.clear.vertex, &self.clear.fragment, format, MTLColorWriteMask::All, "clear")?;
            self.output_psos.insert(format, OutputPso { clear, output });
        }
        Ok(&self.output_psos[&format])
    }

    /// Upload the frame (0x00RRGGBB, `pitch` in pixels) and encode all passes into `cmd`; the
    /// final pass draws into `target` (a BGRA8Unorm or RGBA16Float texture, e.g. a CAMetalLayer drawable)
    /// inside `output` = (x, y, w, h) in target pixels with a top-left origin, clearing only
    /// that rectangle to black first (ruby clears its output area) and leaving the rest of
    /// `target` untouched. `image` = size of the image centered in the output area (ruby
    /// `absoluteWidth/Height`; normally `(output.2, output.3)`).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        cmd: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        pixels: &[u32],
        width: u32,
        height: u32,
        pitch: u32,
        output: (i32, i32, i32, i32),
        image: (u32, u32),
    ) {
        if width == 0 || height == 0 || output.2 <= 0 || output.3 <= 0 {
            return;
        }
        let pitch = pitch.max(width);
        let needed = pitch as usize * (height as usize - 1) + width as usize;
        assert!(pixels.len() >= needed, "pixel buffer too small: {} < {}", pixels.len(), needed);
        if let Err(err) = self.output_frame(cmd, target, &pixels[..needed], width, height, pitch, output, image) {
            // Resource creation failures (out of memory): nothing sensible to draw.
            eprintln!("shaders: {err}");
        }
    }

    /// Upload `pixels` into `texture` (recreated at the right size if needed) through a blit, so
    /// the copy is ordered with the GPU work already encoded in `cmd`.
    #[allow(clippy::too_many_arguments)]
    fn upload(device: &Device, cmd: &ProtocolObject<dyn MTLCommandBuffer>, tex: &mut Tex, staging: &mut Staging, pixels: &[u32], width: u32, height: u32, pitch: u32) -> Result<(), String> {
        if tex.texture.is_none() || tex.width != width || tex.height != height {
            tex.texture = Some(new_texture(device, tex.format, width, height, false)?);
            tex.width = width;
            tex.height = height;
        }
        let (bytes, bpr): (std::borrow::Cow<[u8]>, usize) = if !is_integer(tex.format) && tex.format != e::RGB10_A2 && metal_format(tex.format) == MTLPixelFormat::BGRA8Unorm {
            // fast path: 0xAARRGGBB words are BGRA8 bytes
            // SAFETY: u32 has no padding; u8 alignment is 1.
            let b = unsafe { std::slice::from_raw_parts(pixels.as_ptr() as *const u8, std::mem::size_of_val(pixels)) };
            (b.into(), pitch as usize * 4)
        } else {
            let v = convert_pixels(pixels, width, height, pitch, tex.format, tex.format);
            (v.into(), width as usize * bytes_per_pixel(tex.format))
        };
        let buffer = staging.acquire(device, cmd, bytes.len()).ok_or("Metal: failed to allocate the upload buffer")?;
        // SAFETY: the buffer holds at least `bytes.len()` bytes and no queued GPU work reads it.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.contents().as_ptr() as *mut u8, bytes.len()) };
        let blit = cmd.blitCommandEncoder().ok_or("Metal: no blit encoder")?;
        // SAFETY: the buffer holds `height` rows of `bpr` bytes covering `width` pixels.
        unsafe {
            blit.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                &buffer,
                0,
                bpr,
                bpr * height as usize,
                MTLSize { width: width as usize, height: height as usize, depth: 1 },
                tex.texture.as_ref().unwrap(),
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
            );
        }
        blit.endEncoding();
        Ok(())
    }

    fn bind_units(
        &mut self,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        stage: Stage,
        meta_samplers: &[translate::SamplerSlot],
        units: &[Unit],
        layout: UnitLayout,
    ) {
        for slot in meta_samplers {
            for i in 0..slot.count.max(1) as usize {
                let unit = units[layout.unit(&slot.name, slot.count > 0, i).min(units.len() - 1)];
                let sampler = self.sampler(unit.filter, unit.wrap, unit.integer);
                let t = slot.texture as usize + i;
                let s = slot.sampler as usize + i;
                // SAFETY: indices are within the argument tables (checked against MAX_SAMPLERS).
                unsafe {
                    match stage {
                        Stage::Vertex => {
                            encoder.setVertexTexture_atIndex(Some(unit.texture), t);
                            encoder.setVertexSamplerState_atIndex(Some(&sampler), s);
                        }
                        Stage::Fragment => {
                            encoder.setFragmentTexture_atIndex(Some(unit.texture), t);
                            encoder.setFragmentSamplerState_atIndex(Some(&sampler), s);
                        }
                    }
                }
            }
        }
    }

    fn set_uniforms(encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>, uniforms: &Uniforms, program: &Program) {
        for (stage, meta) in [(Stage::Vertex, &program.vs), (Stage::Fragment, &program.fs)] {
            if meta.uniform_size == 0 {
                continue;
            }
            let data = uniforms.block(meta);
            let ptr = NonNull::new(data.as_ptr() as *mut c_void).unwrap();
            // SAFETY: setBytes copies `data` (< 4 KiB for every known shader; larger blocks
            // are still valid, just slower) before returning.
            unsafe {
                match stage {
                    Stage::Vertex => encoder.setVertexBytes_length_atIndex(ptr, data.len(), UNIFORM_BUFFER as usize),
                    Stage::Fragment => encoder.setFragmentBytes_length_atIndex(ptr, data.len(), UNIFORM_BUFFER as usize),
                }
            }
        }
    }

    /// `OpenGL::output`.
    #[allow(clippy::too_many_arguments)]
    fn output_frame(
        &mut self,
        cmd: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        pixels: &[u32],
        width: u32,
        height: u32,
        pitch: u32,
        output: (i32, i32, i32, i32),
        image: (u32, u32),
    ) -> Result<(), String> {
        let (output_width, output_height) = (output.2 as u32, output.3 as u32);
        let device = self.device.clone();

        // upload the input frame
        let slot = self.staging_next;
        self.staging_next = (slot + 1) % STAGING_SLOTS;
        Self::upload(&device, cmd, &mut self.input, &mut self.staging[slot], pixels, width, height, pitch)?;

        let history_len = self.history.len();
        let pass_count = self.passes.len();
        let display = self.display;
        for index in 0..pass_count {
            // sources[0] is the most recent output: pass index-1, ..., pass 0, input.
            let (src_w, src_h) = if index == 0 { (width, height) } else { let t = &self.passes[index - 1].target; (t.width, t.height) };
            let pass = &mut self.passes[index];
            let target_width = pass.width.resolve(src_w, output_width).max(1);
            let target_height = pass.height.resolve(src_h, output_height).max(1);

            // OpenGLSurface::size: a new target starts zeroed; existing ones are cleared to
            // opaque black by OpenGL::clear() every frame.
            let fresh = pass.target.texture.is_none() || pass.target.width != target_width || pass.target.height != target_height;
            if fresh {
                pass.target.texture = Some(new_texture(&device, pass.target.format, target_width, target_height, true)?);
                pass.target.width = target_width;
                pass.target.height = target_height;
            }

            let mut uniforms = Uniforms::default();
            uniforms.int("phase", pass.phase as i32);
            uniforms.int("historyLength", history_len as i32);
            uniforms.int("sourceLength", (index + 1) as i32);
            uniforms.int("pixmapLength", pass.pixmaps.len() as i32);
            uniforms.size("targetSize", target_width, target_height);
            uniforms.size("outputSize", output_width, output_height);
            uniforms.vec4("displayInfo", display);
            uniforms.viewport(target_width, target_height);

            // texture units: history frames, then sources (newest first), then pixmaps
            let placeholder = self.placeholder.clone();
            let mut owned: Vec<(Retained<Texture>, u32, u32, u32)> = Vec::new();
            for (i, frame) in self.history.iter().enumerate() {
                uniforms.size(format!("historySize[{i}]"), frame.width, frame.height);
                let t = frame.texture.clone().unwrap_or_else(|| placeholder.clone());
                owned.push((t, frame.filter, frame.wrap, frame.format));
            }
            let mut sources = Vec::with_capacity(index + 1);
            for j in (0..index).rev() {
                let t = &self.passes[j].target;
                sources.push((t.texture.clone().unwrap(), t.width, t.height, t.filter, t.wrap, t.format));
            }
            let input = &self.input;
            sources.push((input.texture.clone().unwrap(), width, height, input.filter, input.wrap, input.format));
            for (i, s) in sources.iter().enumerate() {
                uniforms.size(format!("sourceSize[{i}]"), s.1, s.2);
                owned.push((s.0.clone(), s.3, s.4, s.5));
            }
            let pass = &self.passes[index];
            for (i, p) in pass.pixmaps.iter().enumerate() {
                // ruby writes "pixmapSize[bid]" here (a typo); the intended index is used instead.
                uniforms.size(format!("pixmapSize[{i}]"), p.width, p.height);
                owned.push((p.texture.clone().unwrap(), p.filter, p.wrap, p.format));
            }
            let layout = UnitLayout { history: history_len, sources: sources.len(), pixmaps: pass.pixmaps.len() };
            let mut units: Vec<Unit> = owned
                .iter()
                .map(|(t, filter, wrap, format)| Unit { texture: t, filter: *filter, wrap: *wrap, integer: is_integer(*format) })
                .collect();
            // ruby finally applies sources[0]'s filter/wrap to whatever texture is on unit 0
            // (history[0] when the package keeps history).
            units[0].filter = sources[0].3;
            units[0].wrap = sources[0].4;

            let rp = MTLRenderPassDescriptor::new();
            // SAFETY: index 0 is always valid.
            let att = unsafe { rp.colorAttachments().objectAtIndexedSubscript(0) };
            att.setTexture(pass.target.texture.as_deref());
            att.setLoadAction(MTLLoadAction::Clear);
            att.setClearColor(MTLClearColor { red: 0.0, green: 0.0, blue: 0.0, alpha: if fresh { 0.0 } else { 1.0 } });
            att.setStoreAction(MTLStoreAction::Store);
            let encoder = cmd.renderCommandEncoderWithDescriptor(&rp).ok_or("Metal: no render encoder")?;
            encoder.setRenderPipelineState(&pass.pso);
            encoder.setViewport(MTLViewport { originX: 0.0, originY: 0.0, width: target_width as f64, height: target_height as f64, znear: 0.0, zfar: 1.0 });
            Self::set_uniforms(&encoder, &uniforms, &pass.program);
            let vs_samplers = pass.program.vs.samplers.clone();
            let fs_samplers = pass.program.fs.samplers.clone();
            self.bind_units(&encoder, Stage::Vertex, &vs_samplers, &units, layout);
            self.bind_units(&encoder, Stage::Fragment, &fs_samplers, &units, layout);
            // SAFETY: a 4-vertex strip without vertex buffers.
            unsafe { encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4) };
            encoder.endEncoding();

            let pass = &mut self.passes[index];
            pass.phase = (pass.phase + 1) % pass.modulo;
        }

        // final output pass
        let (src, src_w, src_h, src_filter, src_wrap, src_format) = match self.passes.last() {
            Some(p) => (p.target.texture.clone().unwrap(), p.target.width, p.target.height, p.target.filter, p.target.wrap, p.target.format),
            None => (self.input.texture.clone().unwrap(), width, height, self.input.filter, self.input.wrap, self.input.format),
        };
        let fw = Scale { absolute: image.0, relative: self.output_width.relative };
        let fh = Scale { absolute: image.1, relative: self.output_height.relative };
        let target_width = fw.resolve(src_w, output_width);
        let target_height = fh.resolve(src_h, output_height);

        // the output area, clipped to the target (Metal scissor rects must lie inside it)
        let (tw, th) = (target.width() as i64, target.height() as i64);
        let x0 = (output.0 as i64).clamp(0, tw);
        let y0 = (output.1 as i64).clamp(0, th);
        let x1 = (output.0 as i64 + output.2 as i64).clamp(0, tw);
        let y1 = (output.1 as i64 + output.3 as i64).clamp(0, th);
        if x1 > x0 && y1 > y0 {
            let mut uniforms = Uniforms::default();
            uniforms.size("targetSize", target_width, target_height);
            uniforms.size("outputSize", output_width, output_height);
            uniforms.vec4("displayInfo", display);
            uniforms.viewport(output_width, output_height);

            let psos = self.output_pso(target.pixelFormat())?;
            let (clear_pso, output_pso) = (psos.clear.clone(), psos.output.clone());
            let rp = MTLRenderPassDescriptor::new();
            // SAFETY: index 0 is always valid.
            let att = unsafe { rp.colorAttachments().objectAtIndexedSubscript(0) };
            att.setTexture(Some(target));
            att.setLoadAction(MTLLoadAction::Load);
            att.setStoreAction(MTLStoreAction::Store);
            let encoder = cmd.renderCommandEncoderWithDescriptor(&rp).ok_or("Metal: no render encoder")?;
            encoder.setScissorRect(MTLScissorRect { x: x0 as usize, y: y0 as usize, width: (x1 - x0) as usize, height: (y1 - y0) as usize });
            // clear the output area to opaque black
            encoder.setRenderPipelineState(&clear_pso);
            encoder.setViewport(MTLViewport { originX: 0.0, originY: 0.0, width: tw as f64, height: th as f64, znear: 0.0, zfar: 1.0 });
            // SAFETY: a 4-vertex strip without vertex buffers.
            unsafe { encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4) };
            // draw the image (RGB only: the destination alpha stays opaque from the clear)
            encoder.setRenderPipelineState(&output_pso);
            encoder.setViewport(MTLViewport {
                originX: output.0 as f64,
                originY: output.1 as f64,
                width: output_width as f64,
                height: output_height as f64,
                znear: 0.0,
                zfar: 1.0,
            });
            Self::set_uniforms(&encoder, &uniforms, &self.output);
            let units = [Unit { texture: &src, filter: src_filter, wrap: src_wrap, integer: is_integer(src_format) }];
            let layout = UnitLayout { history: 0, sources: 1, pixmaps: 0 };
            let vs_samplers = self.output.vs.samplers.clone();
            let fs_samplers = self.output.fs.samplers.clone();
            self.bind_units(&encoder, Stage::Vertex, &vs_samplers, &units, layout);
            self.bind_units(&encoder, Stage::Fragment, &fs_samplers, &units, layout);
            // SAFETY: as above.
            unsafe { encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4) };
            encoder.endEncoding();
        }

        // rotate history: the oldest frame receives the current one and becomes history[0].
        if let Some(mut frame) = self.history.pop_back() {
            if frame.texture.is_none() || frame.width != width || frame.height != height {
                frame.texture = Some(new_texture(&device, frame.format, width, height, false)?);
                frame.width = width;
                frame.height = height;
            }
            let blit = cmd.blitCommandEncoder().ok_or("Metal: no blit encoder")?;
            // SAFETY: same format and size.
            unsafe { blit.copyFromTexture_toTexture(self.input.texture.as_ref().unwrap(), frame.texture.as_ref().unwrap()) };
            blit.endEncoding();
            self.history.push_front(frame);
        }
        Ok(())
    }
}
