//! Source fixups applied at compile time (the bundled files stay verbatim on disk/in the binary).
//!
//! A few bsnes shaders rely on lenient GLSL compilers or produce NaN with Apple GPUs'
//! exact `acos(1.0) == 0.0`. ruby would print the compile/link error and draw black; we patch the
//! sources minimally so every bundled package translates (glslang, see translate.rs) and runs on Metal. Fixes are applied by
//! exact text match, so user packages are only affected by the generic `texture2D` alias.

/// Returns the source to hand to the GLSL compiler.
pub(crate) fn fix_source(package: &str, file: &str, source: String) -> String {
    let mut source = source;

    // GLSL 1.50 core has no texture2D(); GTU uses it (and also declares `uniform sampler2D
    // texture[]`, which hides the builtin texture() below it). Define a wrapper right after
    // #version, where texture() still names the builtin, and alias texture2D to it.
    if source.contains("texture2D(") && !source.contains("#define texture2D") {
        source = insert_after_version(
            &source,
            "vec4 ruby_compat_texture2D(sampler2D s, vec2 uv) { return texture(s, uv); }\n#define texture2D ruby_compat_texture2D\n",
        );
    }

    for (pkg, name, from, to) in FIXES {
        if package == *pkg && file == *name {
            source = source.replace(from, to);
        }
    }
    source
}

/// (package, file, exact text, replacement)
const FIXES: &[(&str, &str, &str, &str)] = &[
    // bkwtrans(): r == 0 at the screen center gives uv*0/sin(0) = NaN (whole image black on Apple
    // GPUs). lim r->0 of r/sin(r/R) = R.
    (
        "CRT-Geom",
        "crt-geom.fs",
        "  return uv*r/sin(r/R);",
        "  return abs(r) < 1e-6 ? uv*R : uv*r/sin(r/R);",
    ),
    // A local `const float2 texture_size_inv` shadows the `out Vertex` member, which is then never
    // written: Apple's linker rejects the program. Assign the output instead (same value).
    (
        "CRT-Royale",
        "bloom-approx.vs",
        "const float2 texture_size_inv = float2(1.0, 1.0)/ORIG_LINEARIZEDtexture_size;",
        "texture_size_inv = float2(1.0, 1.0)/ORIG_LINEARIZEDtexture_size;",
    ),
    // Same issue with `tile_uv_wrap`.
    (
        "CRT-Royale",
        "mask-resize-horizontal.vs",
        "const float2 tile_uv_wrap = output_video_uv * output_tiles_this_pass;",
        "tile_uv_wrap = output_video_uv * output_tiles_this_pass;",
    ),
];

fn insert_after_version(source: &str, text: &str) -> String {
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        if line.trim_start().starts_with("#version") {
            let end = offset + line.len();
            let mut out = String::with_capacity(source.len() + text.len() + 1);
            out.push_str(&source[..end]);
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(text);
            out.push_str(&source[end..]);
            return out;
        }
        offset += line.len();
    }
    format!("{text}{source}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShaderPackage;

    #[test]
    fn every_fix_matches_its_bundled_source() {
        for (pkg, file, from, _) in FIXES {
            let p = ShaderPackage::builtin(pkg).unwrap();
            let src = p.source(file).unwrap();
            assert_eq!(src.matches(from).count(), 1, "{pkg}/{file}");
            assert!(!fix_source(pkg, file, src).contains(from));
        }
        let p = ShaderPackage::builtin("GTU").unwrap();
        let fixed = fix_source("GTU", "GTU-pass1.fs", p.source("GTU-pass1.fs").unwrap());
        let v = fixed.find("#version").unwrap();
        assert!(v < fixed.find("ruby_compat_texture2D").unwrap());
        assert!(fixed.lines().nth(1).unwrap().starts_with("vec4 ruby_compat_texture2D"));
    }
}
