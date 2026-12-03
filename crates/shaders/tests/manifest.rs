//! Manifest parsing / size computation (no GL needed).

use shaders::manifest::{atof, gl, integer, natural, Manifest, Scale};
use shaders::ShaderPackage;

#[test]
fn number_parsing_matches_nall() {
    assert_eq!(natural("320 px"), 320);
    assert_eq!(natural(""), 0);
    assert_eq!(natural("0x10"), 16);
    assert_eq!(integer("270.0"), 270);
    assert_eq!(integer("-3"), -3);
    assert_eq!(atof("6.25"), 6.25);
    assert_eq!(atof("400"), 400.0);
    assert_eq!(atof("abc"), 0.0);
    assert_eq!(atof("1.5e1x"), 15.0);
}

#[test]
fn scale_rules() {
    assert_eq!(Scale::parse("100%"), Scale { absolute: 0, relative: 1.0 });
    assert_eq!(Scale::parse("6.25%"), Scale { absolute: 0, relative: 0.0625 });
    assert_eq!(Scale::parse("320 px"), Scale { absolute: 320, relative: 0.0 });
    assert_eq!(Scale::parse(""), Scale::default());
    // relative to source, truncating
    assert_eq!(Scale::parse("6.25%").resolve(240, 999), 15);
    assert_eq!(Scale::parse("33%").resolve(100, 999), 33);
    assert_eq!(Scale::parse("400%").resolve(224, 999), 896);
    // absolute wins over output, 0 / "0%" falls back to output
    assert_eq!(Scale::parse("64").resolve(1, 999), 64);
    assert_eq!(Scale::parse("0").resolve(1, 999), 999);
    assert_eq!(Scale::parse("0%").resolve(1, 999), 999);
}

#[test]
fn parse_lcd_cgwg_settings_history() {
    let p = ShaderPackage::builtin("LCD-cgwg").unwrap();
    let m = &p.manifest;
    assert_eq!(m.history, 8);
    assert_eq!(m.input_filter, gl::NEAREST);
    assert_eq!(m.input_wrap, gl::CLAMP_TO_BORDER);
    assert_eq!(m.input_format, gl::RGBA8);
    assert_eq!(m.setting("red"), Some("vec3(1,0,0)"));
    assert_eq!(m.setting("gamma"), Some("3.0"));
    assert_eq!(m.setting("BGR"), Some(""));
    assert_eq!(m.setting("persistence"), Some("0.5"));
    // sorted like ruby's set<Setting>
    let names: Vec<&str> = m.settings.iter().map(|(n, _)| n.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(m.programs.len(), 2);
    assert_eq!(m.programs[0].fragment, "motion-blur.fs");
    assert_eq!(m.programs[0].vertex, "");
    assert_eq!(m.programs[0].filter, gl::NEAREST);
    assert_eq!(m.programs[0].modulo, 300);
    assert_eq!(m.programs[1].filter, gl::LINEAR);
    assert_eq!(m.programs[1].width, Scale::default());

    let src = p.source("lcd-grid.fs").unwrap();
    assert!(src.contains("#define red vec3(1,0,0)\n"));
    assert!(src.contains("#define BGR \n"));
    assert!(!src.contains("#in "));
    // ruby: undefined settings become empty lines
    let mut m2 = m.clone();
    m2.settings.retain(|(n, _)| n != "BGR");
    assert!(!m2.preprocess("#in BGR // comment\nx").contains("BGR"));
}

#[test]
fn parse_crt_royale() {
    let p = ShaderPackage::builtin("CRT-Royale").unwrap();
    let m = &p.manifest;
    assert_eq!(m.programs.len(), 12);
    assert_eq!(m.programs[0].format, gl::RGBA16F);
    assert_eq!(m.programs[2].width, Scale { absolute: 320, relative: 0.0 });
    assert_eq!(m.programs[5].height, Scale { absolute: 0, relative: 0.0625 });
    assert_eq!(m.programs[5].pixmaps.len(), 6);
    assert_eq!(m.programs[5].pixmaps[0].wrap, Some(gl::REPEAT));
    assert_eq!(m.programs[5].pixmaps[0].filter, Some(gl::LINEAR));
    assert_eq!(m.programs[5].pixmaps[0].format, None);
    assert_eq!(m.programs[6].pixmaps.len(), 0);
    for px in &m.programs[7].pixmaps {
        let img = p.image(&px.file).unwrap_or_else(|| panic!("{}", px.file));
        assert!(img.width > 0 && img.height > 0);
        assert_eq!(img.pixels.len(), (img.width * img.height) as usize);
    }
    let (sizes, fin) = m.pass_sizes((256, 224), (800, 600), (640, 480));
    assert_eq!(sizes[1], (256, 896));
    assert_eq!(sizes[5], (64, 15));
    assert_eq!(sizes[6], (800, 600));
    assert_eq!(fin, (640, 480));
}

#[test]
fn parse_misc_packages() {
    // GTU uses tabs; only height given on pass 2 -> width follows the output
    let m = ShaderPackage::builtin("GTU").unwrap().manifest;
    assert_eq!(m.programs.len(), 4);
    assert_eq!(m.programs[0].format, gl::RGBA32F);
    assert_eq!(m.programs[0].wrap, gl::CLAMP_TO_EDGE);
    assert_eq!(m.programs[1].vertex, "GTU-pass2.vs");
    let (sizes, _) = m.pass_sizes((256, 224), (1000, 800), (1000, 800));
    assert_eq!(sizes, vec![(256, 224), (1000, 224), (1000, 224), (1000, 800)]);

    // a modulo written as "270.0" is read like nall's integer() reads it (bsnes's NTSC-MAME
    // package, which is not bundled here, writes it that way)
    let m = Manifest::parse("input\n  filter: linear\n\nprogram\n  filter: linear\n  fragment: a.fs\n\nprogram\n  filter: linear\n  modulo: 270.0\n  fragment: b.fs\n");
    assert_eq!(m.programs[1].modulo, 270);
    assert_eq!(m.input_filter, gl::LINEAR);

    let m = ShaderPackage::builtin("NTSC").unwrap().manifest;
    assert_eq!(m.input_format, gl::RGBA16F);
    assert_eq!(m.programs[0].modulo, 2);
    assert_eq!(m.programs[2].fragment, ""); // default program
    let (sizes, _) = m.pass_sizes((256, 224), (1000, 800), (1000, 800));
    assert_eq!(sizes, vec![(1024, 224), (512, 224), (512, 224)]);

    // CRT-Glow uses the unknown "srgb8" format -> rgba8 (ruby glrFormat default)
    let m = ShaderPackage::builtin("CRT-Glow").unwrap().manifest;
    assert!(m.programs.iter().all(|p| p.format == gl::RGBA8));
    assert_eq!(m.programs[1].height, Scale { absolute: 0, relative: 0.25 });

    let m = ShaderPackage::builtin("Retro").unwrap().manifest;
    assert_eq!(m.output_width, Scale::default());
}

#[test]
fn builtin_library_contents() {
    let names = ShaderPackage::builtin_names();
    // 16 of bsnes's 18 plus the 8 added (the 6 HD presets and the 2 CRT-Guest ones)
    assert_eq!(names.len(), 24);
    for expected in ["AANN", "CRT-Royale", "ScaleFX", "Sharp-Bilinear", "xBR-mode7-960p", "HD-Smooth", "HD-2D", "HD-Vector", "HD-Pixel", "CRT-Guest", "CRT-Guest-Aperture"] {
        assert!(names.contains(&expected), "{expected}");
    }
    // left out because their licences do not fit the program's (NOTICE.md, section 8)
    for omitted in ["NTSC-MAME", "xBRZ"] {
        assert!(!names.contains(&omitted) && ShaderPackage::builtin(omitted).is_none(), "{omitted}");
    }
    assert!(ShaderPackage::builtin("CRT-Geom.shader").is_some());
    assert!(ShaderPackage::builtin("nope").is_none());
    for name in names {
        let p = ShaderPackage::builtin(name).unwrap();
        assert!(!p.manifest.programs.is_empty(), "{name}");
        for prog in &p.manifest.programs {
            for f in [&prog.vertex, &prog.geometry, &prog.fragment] {
                if !f.is_empty() {
                    assert!(p.file(f).is_some(), "{name}: missing {f}");
                }
            }
        }
    }
}

#[test]
fn load_dir_matches_builtin() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("library/CRT-Royale.shader");
    let disk = ShaderPackage::load_dir(&dir).unwrap();
    let builtin = ShaderPackage::builtin("CRT-Royale").unwrap();
    assert_eq!(disk.name, "CRT-Royale");
    assert_eq!(disk.manifest, builtin.manifest);
    for prog in &disk.manifest.programs {
        assert_eq!(disk.file(&prog.fragment), builtin.file(&prog.fragment));
        for px in &prog.pixmaps {
            assert!(disk.file(&px.file).is_some());
        }
    }
    assert!(ShaderPackage::load_dir(std::path::Path::new("/nonexistent.shader")).is_err());
}

#[test]
fn none_and_blur_defaults() {
    let m = Manifest::default();
    assert_eq!(m.input_filter, gl::LINEAR);
    assert_eq!(m.input_wrap, gl::CLAMP_TO_BORDER);
    assert!(m.programs.is_empty());
}
