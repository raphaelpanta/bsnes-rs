//! Port of bsnes' ruby OpenGL video driver shader pipeline (`ruby/video/opengl/*`) to Metal.
//! Includes 16 of the 18 bsnes `.shader` packages (NTSC-MAME and xBRZ are left out: their
//! licences do not fit the program's, see NOTICE.md) and the presets added by this port
//! (library/HD-*.shader, library/CRT-Guest*.shader).
//!
//! * [`ShaderPackage`] — a parsed `.shader` package (bundled or loaded from disk).
//! * [`Pipeline`] — compiles a [`ShaderChoice`] and encodes frames through its passes into a
//!   Metal command buffer.
//!
//! The packages' GLSL 1.50 sources are translated at [`Pipeline::new`] time: glslang compiles
//! them to SPIR-V (Vulkan target with relaxed rules for loose uniforms), SPIRV-Cross emits MSL
//! and reflects uniform offsets / texture slots, and the MSL is compiled with
//! `MTLDevice::newLibraryWithSource`. Uniforms are filled by name exactly as ruby's
//! `glrUniform*` calls (names a shader lacks are ignored).

mod bml;
mod compat;
pub mod manifest;
mod package;
mod pipeline;
mod shaders;
mod translate;

pub use manifest::{Manifest, PixmapDesc, ProgramDesc, Scale};
pub use package::{builtin_library, decode_png, Image, ShaderPackage};
pub use pipeline::{Pipeline, ShaderChoice};

/// Built-in GLSL sources ruby uses when a pass omits `vertex:`/`fragment:` and for the output pass.
pub mod builtin_shaders {
    pub use crate::shaders::*;
}
