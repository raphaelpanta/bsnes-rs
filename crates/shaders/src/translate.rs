//! GLSL 1.50 (ruby's OpenGL dialect) -> SPIR-V (glslang) -> MSL (SPIRV-Cross), plus the
//! reflection the Metal pipeline needs to emulate ruby's by-name `glrUniform*` calls.
//!
//! The bsnes sources are desktop GLSL 1.50: loose (default-block) uniforms, implicitly sized
//! sampler/uniform arrays, interface blocks matched by name between stages, and vertex
//! attributes fed by ruby's VBOs. They are compiled with glslang's Vulkan target plus
//! `GL_EXT_vulkan_glsl_relaxed` rules (`VULKAN_RULES_RELAXED`), which collects loose uniforms
//! into one std140 default uniform block (members keep their names) and gives samplers
//! automatic bindings. A few textual rewrites make up the rest (see [`prepare_vertex`]):
//!
//! * vertex attributes become private globals computed from `gl_VertexIndex` (ruby draws one
//!   4-vertex triangle strip whose attribute values are fixed), and attributes ruby never feeds
//!   get GL's generic-attribute default (0, 0, 0, 1);
//! * `gl_VertexID` -> `gl_VertexIndex`.
//!
//! glslang's own preprocessor runs on the result, so `#define`/`#if` work as in GL.
//! Interface variables of the two separately compiled stages are matched by name (GL's rule:
//! block name + member name, or variable name) by rewriting their `Location` decorations in
//! SPIRV-Cross before MSL generation.

use std::collections::HashMap;

use glslang::{
    Compiler as Glslang, CompilerOptions, ShaderInput, ShaderMessage, ShaderOptions, ShaderSource,
    ShaderStage, SourceLanguage, SpirvVersion, Target, VulkanVersion,
};
use spirv_cross2::compile::msl::{self, BindTarget, MetalPlatform, MslVersion, ResourceBinding};
use spirv_cross2::reflect::{ArrayDimension, DecorationValue, ScalarKind, TypeInner};
use spirv_cross2::spirv::{Decoration, ExecutionModel};
use spirv_cross2::{targets, Compiler, Module};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Vertex,
    Fragment,
}

/// Type of a default-block uniform, as far as ruby's setters care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UniformKind {
    /// int / uint / bool scalar (`glUniform1i` works on these).
    Int,
    /// vec4 (`glUniform4f`).
    Vec4,
    /// mat4 (`glUniformMatrix4fv`), column-major with the given column stride.
    Mat4 { stride: u32 },
    /// Anything else: never written (stays zero, as an unset GL uniform).
    Other,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct UniformSlot {
    pub offset: u32,
    pub kind: UniformKind,
}

/// A combined image sampler (or array of them) and its MSL argument-table slots.
#[derive(Clone, Debug)]
pub(crate) struct SamplerSlot {
    pub name: String,
    pub count: u32,
    /// `[[texture(n)]]` / `[[sampler(n)]]` of element 0; element i uses n + i.
    pub texture: u32,
    pub sampler: u32,
}

/// One translated stage.
#[derive(Clone, Debug)]
pub(crate) struct StageCode {
    pub msl: String,
    pub entry: String,
    /// GL uniform name ("phase", "sourceSize[1]", ...) -> std140 slot in `[[buffer(UNIFORM_BUFFER)]]`.
    pub uniforms: HashMap<String, UniformSlot>,
    /// Size of the uniform block in bytes (0 = the stage has no default-block uniforms).
    pub uniform_size: usize,
    pub samplers: Vec<SamplerSlot>,
}

/// MSL buffer index of the default uniform block in both stages.
pub(crate) const UNIFORM_BUFFER: u32 = 0;

/// Name of the extra uniform carrying the viewport size for ruby's `vertex` attribute.
pub(crate) const VERTEX_SCALE_UNIFORM: &str = "ruby_VertexScale";

/// Locations of interface variables, keyed by GL matching name, shared by the stages of a program.
#[derive(Default, Debug)]
pub(crate) struct Interface {
    map: HashMap<String, (u32, u32)>,
    next: u32,
}

impl Interface {
    fn location(&mut self, key: &str, count: u32) -> u32 {
        if let Some(&(loc, _)) = self.map.get(key) {
            return loc;
        }
        let loc = self.next;
        self.next += count.max(1);
        self.map.insert(key.to_string(), (loc, count));
        loc
    }
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Replace whole-word occurrences of `from` by `to`.
fn replace_word(source: &str, from: &str, to: &str) -> String {
    let b = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    let mut i = 0;
    while let Some(pos) = source[i..].find(from) {
        let start = i + pos;
        let end = start + from.len();
        let before_ok = start == 0 || !is_ident(b[start - 1]);
        let after_ok = end >= b.len() || !is_ident(b[end]);
        if before_ok && after_ok {
            out.push_str(&source[last..start]);
            out.push_str(to);
            last = end;
        }
        i = end;
    }
    out.push_str(&source[last..]);
    out
}

const CXX_ALTERNATIVE_TOKENS: [&str; 10] =
    ["and", "and_eq", "bitand", "bitor", "compl", "not_eq", "or", "or_eq", "xor", "xor_eq"];

/// Rename the definition of `main` (the word `main` followed by `(`) to `to`.
fn rename_main(source: &str, to: &str) -> String {
    let b = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    let mut i = 0;
    while let Some(pos) = source[i..].find("main") {
        let start = i + pos;
        let end = start + 4;
        let before_ok = start == 0 || !is_ident(b[start - 1]);
        let mut j = end;
        while j < b.len() && (b[j] == b' ' || b[j] == b'\t' || b[j] == b'\r' || b[j] == b'\n') {
            j += 1;
        }
        if before_ok && end < b.len() && !is_ident(b[end]) && j < b.len() && b[j] == b'(' {
            out.push_str(&source[last..start]);
            out.push_str(to);
            last = end;
        }
        i = end;
    }
    out.push_str(&source[last..]);
    out
}

/// A global vertex `in` declaration found by [`prepare_vertex`].
struct Attribute {
    ty: String,
    name: String,
    /// `None` = not an array; `Some(None)` = `[]`; `Some(Some(n))` = `[n]`.
    array: Option<Option<String>>,
}

/// Parse `[layout(...)] [qualifiers] in TYPE NAME[ARRAY];` (one declaration per line, as in all
/// known shaders; comma lists are split).
fn parse_in_declaration(line: &str) -> Option<Vec<Attribute>> {
    let code = match line.find("//") {
        Some(p) => &line[..p],
        None => line,
    };
    let mut s = code.trim();
    if let Some(rest) = s.strip_prefix("layout") {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('(')?;
        let close = rest.find(')')?;
        s = rest[close + 1..].trim_start();
    }
    let body = s.strip_suffix(';')?.trim_end();
    let mut tokens = body.split_whitespace().peekable();
    while let Some(&t) = tokens.peek() {
        if matches!(t, "highp" | "mediump" | "lowp" | "smooth" | "flat" | "noperspective" | "centroid" | "invariant") {
            tokens.next();
        } else {
            break;
        }
    }
    if tokens.next()? != "in" {
        return None;
    }
    let ty = tokens.next()?.to_string();
    if !ty.bytes().all(is_ident) {
        return None;
    }
    let rest: String = tokens.collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    for decl in rest.split(',') {
        let decl = decl.trim();
        let (name, array) = match decl.find('[') {
            Some(p) => {
                let inner = decl[p + 1..].trim_end().strip_suffix(']')?.trim();
                (decl[..p].trim(), Some(if inner.is_empty() { None } else { Some(inner.to_string()) }))
            }
            None => (decl, None),
        };
        if name.is_empty() || !name.bytes().all(is_ident) {
            return None;
        }
        out.push(Attribute { ty: ty.clone(), name: name.to_string(), array });
    }
    Some(out)
}

/// Size used for implicitly sized (`[]`) vertex attribute arrays ruby never feeds.
const UNSIZED_ATTRIBUTE_ARRAY: u32 = 16;

/// Vertex stage rewrite: attributes -> globals, `main` wrapper feeding ruby's quad.
pub(crate) fn prepare_vertex(source: &str) -> String {
    let mut lines = Vec::new();
    let mut fed: Vec<(String, String)> = Vec::new(); // (name, type) of ruby-fed attributes
    for line in source.split('\n') {
        let Some(attrs) = parse_in_declaration(line) else {
            lines.push(line.to_string());
            continue;
        };
        let mut replacement = String::new();
        for a in attrs {
            let fed_attr = matches!(a.name.as_str(), "vertex" | "position" | "texCoord") && a.array.is_none();
            if fed_attr {
                replacement.push_str(&format!("{} {}; ", a.ty, a.name));
                replacement.push_str(&format!("\n#define RUBY_ATTRIBUTE_{}\n", a.name));
                if !fed.iter().any(|(n, _)| *n == a.name) {
                    fed.push((a.name.clone(), a.ty.clone()));
                }
            } else {
                // ruby never enables this attribute: GL supplies the generic default (0, 0, 0, 1).
                let value = format!("{}(vec4(0.0, 0.0, 0.0, 1.0))", a.ty);
                match &a.array {
                    None => replacement.push_str(&format!("{} {} = {}; ", a.ty, a.name, value)),
                    Some(size) => {
                        let n = size.clone().unwrap_or_else(|| UNSIZED_ATTRIBUTE_ARRAY.to_string());
                        let count: u32 = n.parse().unwrap_or(UNSIZED_ATTRIBUTE_ARRAY);
                        let values = vec![value; count as usize].join(", ");
                        replacement.push_str(&format!("{ty} {name}[{n}] = {ty}[{n}]({values}); ", ty = a.ty, name = a.name));
                    }
                }
            }
        }
        lines.push(replacement);
    }
    let mut out = lines.join("\n");
    out = replace_word(&out, "gl_VertexID", "gl_VertexIndex");
    out = replace_word(&out, "gl_InstanceID", "gl_InstanceIndex");
    out = rename_main(&out, "ruby_main");
    out.push_str("\n\nuniform vec2 ");
    out.push_str(VERTEX_SCALE_UNIFORM);
    out.push_str(";\nvoid main() {\n");
    out.push_str("  vec2 ruby_corner = vec2(float(gl_VertexIndex & 1), float(gl_VertexIndex >> 1));\n");
    for (name, ty) in &fed {
        let value = match name.as_str() {
            "texCoord" => "vec4(ruby_corner, 0.0, 1.0)".to_string(),
            "position" => "vec4(ruby_corner * 2.0 - 1.0, 0.0, 1.0)".to_string(),
            _ => format!("vec4(ruby_corner * {VERTEX_SCALE_UNIFORM}, 0.0, 1.0)"),
        };
        out.push_str(&format!("#ifdef RUBY_ATTRIBUTE_{name}\n  {name} = {ty}({value});\n#endif\n"));
    }
    out.push_str("  ruby_main();\n}\n");
    out
}

fn glsl_to_spirv(source: &str, stage: Stage, label: &str) -> Result<Vec<u32>, String> {
    let compiler = Glslang::acquire().ok_or("glslang: failed to initialize")?;
    let source = ShaderSource::from(source.to_string());
    let options = CompilerOptions {
        source_language: SourceLanguage::GLSL,
        target: Target::Vulkan { version: VulkanVersion::Vulkan1_1, spirv_version: SpirvVersion::SPIRV1_3 },
        version_profile: None,
        messages: ShaderMessage::DEFAULT,
    };
    let glslang_stage = match stage {
        Stage::Vertex => ShaderStage::Vertex,
        Stage::Fragment => ShaderStage::Fragment,
    };
    let input = ShaderInput::new(&source, glslang_stage, &options, None::<&[(&str, Option<&str>)]>, None)
        .map_err(|e| format!("{label}: {e}"))?;
    let mut builder = glslang::Shader::new(compiler, input);
    builder.options(ShaderOptions::VULKAN_RULES_RELAXED | ShaderOptions::AUTO_MAP_BINDINGS | ShaderOptions::AUTO_MAP_LOCATIONS);
    builder.default_uniform_block_name("ruby_Uniforms");
    builder.default_uniform_block_set_and_binding(1, 0);
    let shader = builder.parse().map_err(|e| format!("shader compiler error in {label}:\n{e}"))?;
    shader.compile().map_err(|e| format!("shader compiler error in {label}:\n{e}"))
}

fn literal(v: Option<DecorationValue>) -> Option<u32> {
    match v {
        Some(DecorationValue::Literal(n)) => Some(n),
        _ => None,
    }
}

type Msl = Compiler<targets::Msl>;

/// `OpTypeStruct` result id -> member count, from raw SPIR-V words.
fn spirv_struct_member_counts(words: &[u32]) -> HashMap<u32, u32> {
    const OP_TYPE_STRUCT: u32 = 30;
    let mut out = HashMap::new();
    let mut i = 5; // header
    while i < words.len() {
        let count = (words[i] >> 16) as usize;
        let op = words[i] & 0xffff;
        if count == 0 || i + count > words.len() {
            break;
        }
        if op == OP_TYPE_STRUCT && count >= 2 {
            out.insert(words[i + 1], count as u32 - 2);
        }
        i += count;
    }
    out
}

/// Number of interface locations a type consumes.
fn location_count(c: &Msl, ty: spirv_cross2::handle::Handle<spirv_cross2::handle::TypeId>) -> u32 {
    let Ok(t) = c.type_description(ty) else { return 1 };
    match t.inner {
        TypeInner::Matrix { columns, .. } => columns,
        TypeInner::Array { base, dimensions, .. } => {
            let n: u32 = dimensions
                .iter()
                .map(|d| match d {
                    ArrayDimension::Literal(n) => *n,
                    _ => 1,
                })
                .product();
            n * location_count(c, base)
        }
        TypeInner::Struct(s) => s.members.iter().map(|m| location_count(c, m.id)).sum(),
        _ => 1,
    }
}

fn err(label: &str, e: impl std::fmt::Display) -> String {
    format!("{label}: SPIRV-Cross: {e}")
}

/// Compile one stage to MSL. `interface` carries name -> location assignments between the
/// stages of one program (translate the vertex stage first). `flip_y` negates clip-space Y.
pub(crate) fn translate(
    source: &str,
    stage: Stage,
    label: &str,
    interface: &mut Interface,
    flip_y: bool,
) -> Result<StageCode, String> {
    // Line continuations (GLSL 4.20, accepted by Apple's GL compiler in 1.50 shaders).
    let mut source = source.replace("\\\r\n", "").replace("\\\n", "");
    // C++ alternative tokens are valid GLSL identifiers (ScaleFX names a variable `or`) but
    // reserved in MSL, and SPIRV-Cross keeps the names.
    for word in CXX_ALTERNATIVE_TOKENS {
        if source.contains(word) {
            source = replace_word(&source, word, &format!("ruby_{word}"));
        }
    }
    let prepared = match stage {
        Stage::Vertex => prepare_vertex(&source),
        Stage::Fragment => source,
    };
    let words = glsl_to_spirv(&prepared, stage, label)?;
    let mut c: Msl = Compiler::new(Module::from_words(&words)).map_err(|e| err(label, e))?;
    let model = match stage {
        Stage::Vertex => ExecutionModel::Vertex,
        Stage::Fragment => ExecutionModel::Fragment,
    };
    let resources = c
        .shader_resources()
        .and_then(|r| r.all_resources())
        .map_err(|e| err(label, e))?;

    // Default uniform block.
    let mut uniforms = HashMap::new();
    let mut uniform_size = 0;
    for ubo in &resources.uniform_buffers {
        let set = literal(c.decoration(ubo.id, Decoration::DescriptorSet).map_err(|e| err(label, e))?).unwrap_or(0);
        let binding = literal(c.decoration(ubo.id, Decoration::Binding).map_err(|e| err(label, e))?).unwrap_or(0);
        let ty = c.type_description(ubo.base_type_id).map_err(|e| err(label, e))?;
        let TypeInner::Struct(s) = ty.inner else { continue };
        uniform_size = s.size;
        for m in &s.members {
            let Some(name) = m.name.as_ref().map(|n| n.to_string()) else { continue };
            let mt = c.type_description(m.id).map_err(|e| err(label, e))?;
            let (elem_ty, count, stride) = match &mt.inner {
                TypeInner::Array { base, dimensions, stride, .. } if dimensions.len() == 1 => {
                    let n = match dimensions[0] {
                        ArrayDimension::Literal(n) => n,
                        _ => 1,
                    };
                    (*base, Some(n), stride.or(m.array_stride).unwrap_or(16))
                }
                _ => (m.id, None, 0),
            };
            let et = c.type_description(elem_ty).map_err(|e| err(label, e))?;
            let kind = match et.inner {
                TypeInner::Scalar(sc) if matches!(sc.kind, ScalarKind::Int | ScalarKind::Uint | ScalarKind::Bool) => UniformKind::Int,
                TypeInner::Vector { width: 4, scalar } if scalar.kind == ScalarKind::Float => UniformKind::Vec4,
                TypeInner::Matrix { columns: 4, rows: 4, scalar } if scalar.kind == ScalarKind::Float => {
                    UniformKind::Mat4 { stride: m.matrix_stride.unwrap_or(16) }
                }
                _ => UniformKind::Other,
            };
            match count {
                None => {
                    uniforms.insert(name, UniformSlot { offset: m.offset, kind });
                }
                Some(n) => {
                    for i in 0..n {
                        let slot = UniformSlot { offset: m.offset + i * stride, kind };
                        uniforms.insert(format!("{name}[{i}]"), slot);
                        if i == 0 {
                            // GL: the bare array name refers to element 0.
                            uniforms.insert(name.clone(), slot);
                        }
                    }
                }
            }
        }
        c.add_resource_binding(
            model,
            ResourceBinding::Qualified { set, binding },
            &BindTarget { buffer: UNIFORM_BUFFER, texture: 0, sampler: 0, count: None },
        )
        .map_err(|e| err(label, e))?;
    }

    // Samplers: consecutive texture/sampler slots in declaration order.
    let mut samplers = Vec::new();
    let mut next = 0u32;
    for (index, res) in resources.sampled_images.iter().enumerate() {
        // glslang's automatic bindings can collide (every sampler array got binding 0): give
        // each sampler its own binding in a set of its own.
        let (set, binding) = (2, index as u32);
        c.set_decoration(res.id, Decoration::DescriptorSet, Some(DecorationValue::Literal(set))).map_err(|e| err(label, e))?;
        c.set_decoration(res.id, Decoration::Binding, Some(DecorationValue::Literal(binding))).map_err(|e| err(label, e))?;
        let ty = c.type_description(res.type_id).map_err(|e| err(label, e))?;
        let count = match &ty.inner {
            TypeInner::Array { dimensions, .. } => dimensions
                .iter()
                .map(|d| match d {
                    ArrayDimension::Literal(n) => *n,
                    _ => 1,
                })
                .product(),
            _ => 1,
        };
        let is_array = matches!(ty.inner, TypeInner::Array { .. });
        c.add_resource_binding(
            model,
            ResourceBinding::Qualified { set, binding },
            &BindTarget {
                buffer: 0,
                texture: next,
                sampler: next,
                count: None,
            },
        )
        .map_err(|e| err(label, e))?;
        let name = res.name.to_string();
        samplers.push(SamplerSlot { name, count: if is_array { count } else { 0 }, texture: next, sampler: next });
        next += count.max(1);
    }

    // Interface variables matched by GL name between stages.
    let vars = match stage {
        Stage::Vertex => &resources.stage_outputs,
        Stage::Fragment => &resources.stage_inputs,
    };
    let struct_members = spirv_struct_member_counts(&words);
    for var in vars {
        // SPIRV-Cross only describes structs with member offsets (absent on interface blocks):
        // set temporary ones.
        let members = struct_members.get(&var.base_type_id.id()).copied().unwrap_or(0);
        for i in 0..members {
            c.set_member_decoration_by_handle(var.base_type_id, i, Decoration::Offset, Some(DecorationValue::Literal(i * 16)))
                .map_err(|e| err(label, e))?;
        }
        let block = {
            let ty = c.type_description(var.base_type_id).map_err(|e| err(label, e))?;
            match &ty.inner {
                TypeInner::Struct(s) => {
                    let members: Vec<(u32, String, u32)> = s
                        .members
                        .iter()
                        .map(|m| {
                            let name = m.name.as_ref().map(|n| n.to_string()).unwrap_or_else(|| m.index.to_string());
                            (m.index as u32, name, location_count(&c, m.id))
                        })
                        .collect();
                    let block = c.name(var.base_type_id).map_err(|e| err(label, e))?.map(|n| n.to_string()).unwrap_or_default();
                    Some((block, members))
                }
                _ => None,
            }
        };
        for i in 0..members {
            c.set_member_decoration_by_handle(var.base_type_id, i, Decoration::Offset, None::<DecorationValue>)
                .map_err(|e| err(label, e))?;
        }
        match block {
            Some((block, members)) => {
                for (index, name, n) in members {
                    let loc = interface.location(&format!("{block}.{name}"), n);
                    c.set_member_decoration_by_handle(var.base_type_id, index, Decoration::Location, Some(DecorationValue::Literal(loc)))
                        .map_err(|e| err(label, e))?;
                }
            }
            None => {
                let n = location_count(&c, var.type_id);
                let loc = interface.location(var.name.as_ref(), n);
                c.set_decoration(var.id, Decoration::Location, Some(DecorationValue::Literal(loc)))
                    .map_err(|e| err(label, e))?;
            }
        }
    }
    if stage == Stage::Fragment {
        // Single color attachment: ruby binds "fragColor" to location 0 (others follow).
        let outs = &resources.stage_outputs;
        let first = outs.iter().position(|o| o.name.as_ref() == "fragColor").unwrap_or(0);
        let mut loc = 1;
        for (i, o) in outs.iter().enumerate() {
            let l = if i == first { 0 } else { loc };
            if i != first {
                loc += 1;
            }
            c.set_decoration(o.id, Decoration::Location, Some(DecorationValue::Literal(l)))
                .map_err(|e| err(label, e))?;
        }
    }

    let mut options = msl::CompilerOptions::default();
    options.version = MslVersion::new(2, 3, 0);
    options.platform = MetalPlatform::MacOS;
    options.common.flip_vertex_y = flip_y;
    let artifact = c.compile(&options).map_err(|e| err(label, e))?;
    // SPIRV-Cross renames `main` (reserved in MSL) while compiling.
    let entry = artifact
        .cleansed_entry_point_name("main", model)
        .map_err(|e| err(label, e))?
        .map(|s| s.to_string())
        .unwrap_or_else(|| "main0".to_string());
    Ok(StageCode { msl: artifact.to_string(), entry, uniforms, uniform_size, samplers })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::{OPENGL_FRAGMENT_SHADER, OPENGL_OUTPUT_VERTEX_SHADER, OPENGL_VERTEX_SHADER};
    use crate::ShaderPackage;

    #[test]
    fn every_bundled_stage_translates() {
        let mut failures = Vec::new();
        let mut i = Interface::default();
        translate(OPENGL_OUTPUT_VERTEX_SHADER, Stage::Vertex, "output.vs", &mut i, false).unwrap();
        translate(OPENGL_FRAGMENT_SHADER, Stage::Fragment, "default.fs", &mut i, false).unwrap();
        for name in ShaderPackage::builtin_names() {
            let p = ShaderPackage::builtin(name).unwrap();
            for d in &p.manifest.programs {
                let vs = p.source(&d.vertex).map(|s| crate::compat::fix_source(name, &d.vertex, s)).unwrap_or(OPENGL_VERTEX_SHADER.to_string());
                let fs = p.source(&d.fragment).map(|s| crate::compat::fix_source(name, &d.fragment, s)).unwrap_or(OPENGL_FRAGMENT_SHADER.to_string());
                let mut i = Interface::default();
                match translate(&vs, Stage::Vertex, &format!("{name}/{}", d.vertex), &mut i, true) {
                    Ok(v) => eprintln!("{name}/{}: samplers {:?} uniforms {}", d.vertex, v.samplers, v.uniforms.len()),
                    Err(e) => failures.push(e),
                }
                match translate(&fs, Stage::Fragment, &format!("{name}/{}", d.fragment), &mut i, false) {
                    Ok(v) => eprintln!("{name}/{}: samplers {:?} uniforms {}", d.fragment, v.samplers, v.uniforms.len()),
                    Err(e) => failures.push(e),
                }
            }
        }
        for f in &failures {
            eprintln!("{}", &f[..f.len().min(3000)]);
        }
        assert!(failures.is_empty(), "{} failures", failures.len());
    }
}
