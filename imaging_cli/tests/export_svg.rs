// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Exercise SVG export and read the result back independently of the capture.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn archive(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test_assets/archives")
        .join(format!("{name}.imgscene"))
}

fn run(command: &str, input: &Path, output: &Path) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_imaging"));
    cmd.arg(command);
    if command != "export-svg" {
        cmd.args(["--backend", "tiny-skia"]);
    }
    let result = cmd.arg(input).arg(output).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn source_text_labels_outlines_without_changing_pixels() {
    use imaging::{
        GlyphText, Painter, TextCluster, TextDirection,
        peniko::{Blob, Color, FontData},
        record::{Glyph, Scene},
    };
    use imaging_scene_io::SerializeConfig;

    // Noto Serif at 48 px. The second glyph is the ffi ligature.
    let data = include_bytes!("../../test_assets/fonts/NotoSerif-Regular.ttf");
    let font = FontData::new(Blob::from(data.to_vec()), 0);
    let source = GlyphText::new(
        "office",
        TextDirection::LeftToRight,
        [1, 3, 1, 1].map(|bytes| TextCluster { bytes, glyphs: 1 }),
    );
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .glyphs(&font, Color::BLACK)
        .font_size(48.)
        .source_text(&source)
        .fill_glyphs(
            [(82, 4.), (2170, 32.), (70, 80.), (72, 104.)].map(|(id, x)| Glyph { id, x, y: 52. }),
        );

    let input = std::env::temp_dir().join(format!("imaging-label-{}.imgscene", std::process::id()));
    let svg = input.with_extension("svg");
    let png = input.with_extension("png");
    let render = |include| {
        let config = if include {
            SerializeConfig::new()
        } else {
            SerializeConfig::new().with_source_text(false)
        };
        config
            .capture(&scene, 144, 64)
            .unwrap()
            .write_to(fs::File::create(&input).unwrap())
            .unwrap();
        run("export-svg", &input, &svg);
        let xml = fs::read_to_string(&svg).unwrap();
        let document = usvg::roxmltree::Document::parse(&xml).unwrap();
        let path = document
            .descendants()
            .find(|n| n.has_tag_name("path"))
            .unwrap();
        assert_eq!(path.attribute("aria-label"), include.then_some("office"));
        assert_eq!(path.attribute("direction"), include.then_some("ltr"));
        assert!(!xml.contains("<text"));
        run("render-svg", &svg, &png);
        image::open(&png).unwrap().into_rgba8()
    };
    let labeled = render(true);
    assert!(labeled.pixels().any(|p| p[3] != 0));
    assert_eq!(labeled, render(false));
    for file in [input, svg, png] {
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn export_and_render_bundled_captures() {
    for name in ["showcase", "overstory-dashboard"] {
        let input = archive(name);
        let svg =
            std::env::temp_dir().join(format!("imaging-export-{name}-{}.svg", std::process::id()));
        let png = svg.with_extension("png");
        let direct = svg.with_extension("direct.png");
        run("export-svg", &input, &svg);
        let xml = fs::read_to_string(&svg).unwrap();
        assert!(xml.contains("<path"));
        assert!(xml.contains("<mask"));
        assert!(xml.contains("data:image/png;base64,"));
        assert!(!xml.contains("<text"));
        run("render-svg", &svg, &png);
        run("replay", &input, &direct);
        let actual = image::open(&png).unwrap().into_rgba8();
        let reference = image::open(&direct).unwrap().into_rgba8();
        assert_eq!(actual.dimensions(), reference.dimensions());
        if name == "showcase" {
            // Well outside the 2x2 texture. SVG's default repeat would tile four colors.
            assert_eq!(actual.get_pixel(300, 260).0, [250, 225, 111, 255]);
        } else {
            assert_eq!(actual.get_pixel(700, 60).0, [20, 45, 75, 255]);
            // The first text row must contain ink even without the archived font.
            assert!((24..60).any(|y| (28..140).any(|x| actual.get_pixel(x, y)[3] > 128)));
        }
        // Compare visible contributions. Measuring straight RGB overweights
        // nearly transparent pixels on the edges of unhinted glyphs.
        let difference: u64 = actual
            .pixels()
            .zip(reference.pixels())
            .map(|(a, b)| {
                let premul = |pixel: &image::Rgba<u8>| {
                    let [r, g, b, a] = pixel.0.map(u64::from);
                    [r * a, g * a, b * a, 255 * a]
                };
                premul(a)
                    .into_iter()
                    .zip(premul(b))
                    .map(|(x, y)| x.abs_diff(y))
                    .max()
                    .unwrap()
            })
            .sum();
        let pixels = u64::from(reference.width()) * u64::from(reference.height());
        // Allow less than one 8-bit level of mean error per pixel.
        assert!(
            difference < pixels * 255,
            "{name}: {difference} over {pixels} pixels"
        );
        for path in [svg, png, direct] {
            fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn rejects_bad_input_before_writing_and_accepts_viewport_override() {
    let output = std::env::temp_dir().join(format!("imaging-export-{}.svg", std::process::id()));
    fs::write(&output, "keep").unwrap();
    let export = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_imaging"))
            .arg("export-svg")
            .arg(archive(name))
            .args(["640", "480"])
            .arg(&output)
            .output()
            .unwrap()
    };
    assert!(!export("validation_error").status.success());
    assert_eq!(fs::read_to_string(&output).unwrap(), "keep");
    assert!(export("diagnostics").status.success());
    assert!(
        fs::read_to_string(&output)
            .unwrap()
            .contains("viewBox=\"0 0 640 480\"")
    );
    fs::remove_file(output).unwrap();
}
