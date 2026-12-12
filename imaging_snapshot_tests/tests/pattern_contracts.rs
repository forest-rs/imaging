// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Pixel contracts for repeating scenes and their archive representation.

#![cfg(any(
    feature = "skia",
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "vello",
    feature = "vello_hybrid"
))]

use imaging::{
    ImageRenderer, Painter, Pattern,
    record::{Glyph, Scene},
};
use imaging_scene_io::SceneArchive;
use kurbo::{Affine, Rect};
use peniko::{Blob, Color, FontData};
use skrifa::MetadataProvider as _;
use svg_imaging::{ParseOptions, RenderOptions, SvgDocument};

fn check_patterns(renderer: &mut dyn ImageRenderer) {
    // The translated repeat puts red at x=3..7 and x=11..15. Excess content
    // beyond the tile must not spill into the transparent half of its neighbor.
    let svg = SvgDocument::from_str(
        "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='16'>
          <defs><pattern id='p' x='2' width='8' height='4' patternUnits='userSpaceOnUse'
                         patternTransform='translate(1 0)'>
            <rect width='4' height='4' fill='red'/>
            <rect x='12' width='4' height='4' fill='blue'/>
          </pattern></defs>
          <rect width='24' height='8' fill='url(#p)' fill-opacity='0.5'/>
          <path d='M0 12H24' fill='none' stroke='url(#p)' stroke-width='4'/>
        </svg>",
        &ParseOptions::default(),
    )
    .unwrap();
    let mut scene = Scene::new();
    let report = svg
        .render(&mut Painter::new(&mut scene), &RenderOptions::default())
        .unwrap();
    assert!(report.is_fully_supported(), "{report:?}");
    let image = renderer.render_source(&mut &scene, 24, 16).unwrap();
    for (y, alpha) in [(4, 128_u8), (12, 255)] {
        for x in [1, 5, 9, 13, 17, 21] {
            let offset = (y * 24 + x) * 4;
            let pixel = &image.data[offset..offset + 4];
            if x % 8 == 5 {
                assert!(
                    pixel[0] >= 253 && pixel[2] == 0 && pixel[3].abs_diff(alpha) <= 1,
                    "red at ({x},{y}), got {pixel:?}"
                );
            } else {
                assert_eq!(pixel[3], 0, "gap at ({x},{y}), got {pixel:?}");
            }
        }
    }
    let archive = SceneArchive::capture(&scene, 24, 16).unwrap();
    let mut replay = archive.to_scene().unwrap();
    assert!(
        image == renderer.render_source(&mut replay, 24, 16).unwrap(),
        "capture changed pattern coverage"
    );

    // Object-relative units and the viewBox resolve to an eight-pixel tile.
    // The inner pattern fills only its left half, repeating every two pixels.
    let nested = SvgDocument::from_str(
        "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='16'>
          <defs>
            <pattern id='inner' width='2' height='2' patternUnits='userSpaceOnUse'>
              <rect width='1' height='2' fill='white'/>
            </pattern>
            <pattern id='outer' width='.5' height='1' viewBox='0 0 8 8'>
              <rect width='4' height='8' fill='url(#inner)'/>
            </pattern>
          </defs>
          <rect x='2' y='2' width='16' height='8' fill='url(#outer)'/>
        </svg>",
        &ParseOptions::default(),
    )
    .unwrap();
    let mut scene = Scene::new();
    let report = nested
        .render(&mut Painter::new(&mut scene), &RenderOptions::default())
        .unwrap();
    assert!(report.is_fully_supported(), "{report:?}");
    let image = renderer.render_source(&mut &scene, 24, 16).unwrap();
    for x in 2..18 {
        let a = image.data[(24 * 5 + x) * 4 + 3];
        assert_eq!(
            a,
            if matches!((x - 2) % 8, 0 | 2) { 255 } else { 0 },
            "nested tile x={x}"
        );
    }

    // A nonzero source origin must survive both brush and geometry transforms.
    let mut tile = Scene::new();
    Painter::new(&mut tile).fill_rect(Rect::new(2., 1., 4., 5.), Color::WHITE);
    let pattern = Pattern::new(tile, Rect::new(2., 1., 6., 5.));
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .fill(Rect::new(0., 0., 12., 8.), &pattern)
        .transform(Affine::scale(2.))
        .brush_transform(Some(Affine::translate((1., 0.))))
        .draw();
    let image = renderer.render_source(&mut &scene, 24, 16).unwrap();
    for x in [0, 4, 8, 12, 16, 20] {
        let a = image.data[(24 * 3 + x) * 4 + 3];
        assert_eq!(a, if x % 8 == 0 { 255 } else { 0 }, "x={x}");
    }

    // The tile is sampled across glyph ink, clipped by the glyph's coverage.
    let bytes = include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf");
    let id = skrifa::FontRef::new(bytes)
        .unwrap()
        .charmap()
        .map('H')
        .unwrap()
        .to_u32();
    let font = FontData::new(Blob::from(bytes.to_vec()), 0);
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .glyphs(&font, &pattern)
        .font_size(48.)
        .fill_glyphs([Glyph { id, x: 2., y: 52. }]);
    let image = renderer.render_source(&mut &scene, 64, 64).unwrap();
    let mut ink = 0;
    for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 128 {
            assert!(i % 4 >= 2, "outside stripe at x={}", i % 64);
            ink += 1;
        }
    }
    assert!(ink > 40, "missing patterned glyph");
}

#[test]
#[cfg(feature = "skia")]
fn skia() {
    check_patterns(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[test]
#[cfg(feature = "tiny_skia")]
fn tiny_skia() {
    check_patterns(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}

#[cfg(feature = "vello_cpu")]
#[test]
fn raster_cache_reuses_only_matching_resolutions() {
    use imaging::render::{ImageRendererError, RasterBrushCache, RenderUnsupportedError};
    let mut cache = RasterBrushCache::default();
    let mut sizes = Vec::new();
    let mut resolve = |pattern: &Pattern, scale, x| {
        let mut placement = Some(Affine::translate((x, 0.)));
        cache.resolve(
            pattern.into(),
            Affine::scale(scale),
            &mut placement,
            |w, h| {
                sizes.push((w, h));
                imaging_vello_cpu::VelloCpuRenderer::new(w, h)
            },
        )?;
        Ok::<_, ImageRendererError>(placement.unwrap())
    };
    let tile = Rect::new(0., 0., 8., 4.);
    let pattern = Pattern::new(Scene::new(), tile);
    resolve(&pattern, 1., 0.).unwrap();
    assert_eq!(
        resolve(&pattern.clone(), 1., 2.).unwrap(),
        Affine::translate((2., 0.)),
        "cache hits preserve placement"
    );
    resolve(&pattern, 2., 0.).unwrap();
    resolve(&Pattern::new(Scene::new(), tile), 2., 0.).unwrap();
    assert!(
        matches!(
            resolve(&pattern, 1000., 0.),
            Err(ImageRendererError::Unsupported(
                RenderUnsupportedError::Pattern
            ))
        ),
        "oversized patterns must fail before allocation"
    );
    assert_eq!(
        sizes,
        [(8, 4), (16, 8), (16, 8)],
        "cache identity includes the scene and resolution"
    );
}

#[test]
#[cfg(feature = "vello_cpu")]
fn vello_cpu() {
    check_patterns(&mut imaging_vello_cpu::VelloCpuRenderer::new(24, 16));
}

#[test]
#[cfg(feature = "vello")]
fn vello() {
    if let Some(mut renderer) = imaging_snapshot_tests::gpu::vello() {
        check_patterns(&mut renderer);
    }
}

#[test]
#[cfg(feature = "vello_hybrid")]
fn vello_hybrid() {
    if let Some(mut renderer) = imaging_snapshot_tests::gpu::vello_hybrid() {
        check_patterns(&mut renderer);
    }
}
