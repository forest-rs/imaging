// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Rendered contracts for glyph runs.

#![cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello",
    feature = "vello_hybrid"
))]

use imaging::{
    GlyphPixelSnap, ImageRenderer, Painter, RgbaImage,
    record::{PaintBounds, PaintBoundsEstimate, Scene},
};
use kurbo::{Affine, Vec2};
use peniko::{Blob, Color, FontData};
use skrifa::MetadataProvider as _;
use std::sync::{Arc, OnceLock};

fn font() -> &'static FontData {
    static FONT: OnceLock<FontData> = OnceLock::new();
    FONT.get_or_init(|| {
        FontData::new(
            Blob::new(Arc::new(include_bytes!(
                "../../test_assets/fonts/NotoSans-Regular.ttf"
            ))),
            0,
        )
    })
}

fn render(
    renderer: &mut dyn ImageRenderer,
    amount: Vec2,
    transform: Affine,
    glyph_transform: Option<Affine>,
    hint: bool,
) -> RgbaImage {
    let bytes = include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf");
    let id = skrifa::FontRef::new(bytes)
        .unwrap()
        .charmap()
        .map('H')
        .unwrap()
        .to_u32();
    let font = font();
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .glyphs(font, Color::WHITE)
        .font_size(32.0)
        .pixel_snap(if hint {
            GlyphPixelSnap::Hinted
        } else {
            GlyphPixelSnap::None
        })
        .font_embolden(amount)
        .transform(transform)
        .glyph_transform(glyph_transform)
        .fill_glyphs([imaging::record::Glyph { id, x: 0.0, y: 0.0 }]);
    let image = renderer.render_source(&mut &scene, 128, 128).unwrap();
    let PaintBoundsEstimate::Estimated(rect) = scene.estimate_paint_bounds().unwrap() else {
        panic!("expected estimated glyph extents");
    };
    assert_eq!(
        scene.paint_bounds().unwrap(),
        PaintBounds::Unknown,
        "estimated glyphs must not become culling bounds"
    );
    let [left, top, right, bottom] = bounds(&image);
    // Compare ink edges to ink edges. The hinted estimate includes an extra
    // device pixel on each side, independently of the scale of the run.
    let ink = if hint { rect.inflate(-1., -1.) } else { rect };
    let edges = [ink.x0, ink.y0, ink.x1, ink.y1];
    for (estimated, actual) in edges.into_iter().zip([left, top, right + 1, bottom + 1]) {
        assert!(
            (estimated - f64::from(actual)).abs() <= 2.0,
            "estimate {rect:?}, rendered {:?}, hint={hint}",
            bounds(&image)
        );
    }
    image
}

fn bounds(image: &RgbaImage) -> [i32; 4] {
    let mut bounds = [128, 128, -1, -1];
    let (pixels, _) = image.data.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        if pixel[3] < 128 {
            continue;
        }
        let x = i32::try_from(index % 128).unwrap();
        let y = i32::try_from(index / 128).unwrap();
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    }
    assert!(bounds[2] >= bounds[0], "glyph must render");
    bounds
}

#[test]
fn glyph_estimates_apply_stroke_and_hinting_in_their_own_spaces() {
    use imaging::GlyphStyle;
    use imaging::record::{Draw, Glyph, GlyphRun};
    use kurbo::{Join, Stroke};
    let mut run = GlyphRun::new(font().clone());
    run.glyphs.push(Glyph {
        id: 36,
        x: 1.,
        y: 10.25,
    });
    run.glyph_transform = Some(Affine::scale(4.));
    run.transform = Affine::scale(2.);
    let estimate = |run: &GlyphRun| {
        let mut scene = Scene::new();
        scene.draw(Draw::GlyphRun(run.clone()));
        let PaintBoundsEstimate::Estimated(rect) = scene.estimate_paint_bounds().unwrap() else {
            panic!("expected estimated ink");
        };
        rect
    };
    let fill = estimate(&run);
    run.pixel_snap = GlyphPixelSnap::Baseline;
    let snapped = estimate(&run);
    assert_eq!(snapped, fill + Vec2::new(0., 0.5), "snap after scaling");
    run.pixel_snap = GlyphPixelSnap::Hinted;
    assert_eq!(
        estimate(&run),
        snapped.inflate(1., 1.),
        "hinting allowance is in device pixels"
    );
    run.style = GlyphStyle::Stroke(Stroke::new(2.).with_join(Join::Round));
    assert_eq!(
        estimate(&run),
        snapped.inflate(3., 3.),
        "stroke expands in run space"
    );
    run.glyphs.push(Glyph {
        id: 36,
        x: 61.,
        y: 10.25,
    });
    assert_eq!(
        estimate(&run).x1,
        snapped.x1 + 123.,
        "include all glyph origins"
    );
}

fn expansion(
    renderer: &mut dyn ImageRenderer,
    transform: Affine,
    glyph_transform: Option<Affine>,
    amount: Vec2,
    expected: [i32; 2],
    hint: bool,
) {
    let base = bounds(&render(
        renderer,
        Vec2::ZERO,
        transform,
        glyph_transform,
        hint,
    ));
    let bold = bounds(&render(renderer, amount, transform, glyph_transform, hint));
    let actual = [
        base[0] - bold[0],
        base[1] - bold[1],
        bold[2] - base[2],
        bold[3] - base[3],
    ];
    for (actual, expected) in
        actual
            .into_iter()
            .zip([expected[0], expected[1], expected[0], expected[1]])
    {
        assert!(
            (actual - expected).abs() <= 1,
            "expansion: base={base:?}, bold={bold:?}, expected={expected}"
        );
    }
    // Reusing a renderer must not confuse plain and expanded outline caches.
    assert_eq!(
        base,
        bounds(&render(
            renderer,
            Vec2::ZERO,
            transform,
            glyph_transform,
            hint
        )),
        "plain outline cache entries must survive emboldened draws"
    );
}

fn independent_axes(renderer: &mut dyn ImageRenderer, hint: bool) {
    let transform = Affine::translate((24.0, 70.0));
    expansion(renderer, transform, None, Vec2::new(3.0, 0.0), [3, 0], hint);
    expansion(renderer, transform, None, Vec2::new(0.0, 3.0), [0, 3], hint);
    expansion(renderer, transform, None, Vec2::new(3.0, 2.0), [3, 2], hint);
}

fn transformed_expansion(renderer: &mut dyn ImageRenderer) {
    for hint in [false, true] {
        expansion(
            renderer,
            Affine::translate((24.0, 90.0)) * Affine::scale(2.0),
            None,
            Vec2::new(3.0, 2.0),
            [6, 4],
            hint,
        );
        expansion(
            renderer,
            Affine::translate((24.0, 90.0)),
            Some(Affine::scale_non_uniform(2.0, 1.5)),
            Vec2::new(3.0, 2.0),
            [6, 3],
            hint,
        );
        expansion(
            renderer,
            Affine::translate((24.0, 30.0)) * Affine::rotate(core::f64::consts::FRAC_PI_2),
            None,
            Vec2::new(3.0, 2.0),
            [2, 3],
            hint,
        );
    }
}

fn brush_and_opacity(renderer: &mut dyn ImageRenderer) {
    let bytes = include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf");
    let id = skrifa::FontRef::new(bytes)
        .unwrap()
        .charmap()
        .map('H')
        .unwrap()
        .to_u32();
    let font = font();
    let image = imaging::ImageBrush::new(peniko::ImageData {
        data: Blob::new(Arc::new([255_u8, 0, 0, 255, 0, 0, 255, 255])),
        width: 2,
        height: 1,
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::Alpha,
    })
    .with_sampler(peniko::ImageSampler::default().with_quality(peniko::ImageQuality::Low));
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        imaging::GroupRef::new().with_clip(imaging::ClipRef::fill(kurbo::Rect::new(
            20.0, 20.0, 80.0, 85.0,
        ))),
        |p| {
            p.glyphs(font, &image)
                .font_size(32.0)
                .pixel_snap(GlyphPixelSnap::Hinted)
                .font_embolden(Vec2::new(3.0, 2.0))
                .transform(Affine::translate((24.0, 70.0)))
                .brush_transform(Some(Affine::scale(16.0)))
                .composite(imaging::Composite::new(peniko::BlendMode::default(), 0.5))
                .fill_glyphs([imaging::record::Glyph {
                    id,
                    x: 10.0,
                    y: 0.0,
                }]);
        },
    );
    let image = renderer.render_source(&mut &scene, 128, 128).unwrap();
    let mut colors = [false; 2];
    let (pixels, _) = image.data.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        assert!(pixel[3] <= 129, "opacity must be applied once: {pixel:?}");
        if pixel[3] < 120 {
            continue;
        }
        let x = index % 128;
        let expected = if x < 40 { [255, 0, 0] } else { [0, 0, 255] };
        assert!(
            pixel[..3]
                .iter()
                .zip(expected)
                .all(|(a, b)| a.abs_diff(b) <= 2),
            "run-space brush at x={x}: {pixel:?}, expected {expected:?}"
        );
        colors[usize::from(x >= 40)] = true;
    }
    assert!(
        colors.into_iter().all(|seen| seen),
        "both image brush colors must render"
    );
}

fn opacity_sources(renderer: &mut dyn ImageRenderer) {
    use imaging::{Composite, GroupRef};
    use kurbo::{Line, Rect, Stroke};
    let id = skrifa::FontRef::new(font().data.data())
        .unwrap()
        .charmap()
        .map('H')
        .unwrap()
        .to_u32();

    // Disjoint strips contain a fill, stroke, image, filled glyph and stroked glyph.
    // Reuse one renderer so a cached glyph also has to respect changes of alpha.
    for (alpha, draw, group, expected) in [
        (255, 1., 1., 255_u8),
        (0, 1., 1., 0),
        (128, 1., 1., 128),
        (128, 0.5, 1., 64),
        (128, 0.5, 0.5, 32),
        (255, 1., 1., 255),
    ] {
        let mut scene = Scene::new();
        let color = Color::from_rgba8(240, 80, 40, alpha);
        let composite = Composite {
            alpha: draw,
            ..Composite::default()
        };
        let image = imaging::ImageBrush::new(peniko::ImageData {
            data: Blob::new(Arc::new([240, 80, 40, alpha])),
            width: 1,
            height: 1,
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
        });
        Painter::new(&mut scene).with_group(
            GroupRef::new().with_composite(Composite {
                alpha: group,
                ..Composite::default()
            }),
            |p| {
                p.fill(Rect::new(2., 2., 22., 36.), color)
                    .composite(composite)
                    .draw();
                p.stroke(Line::new((36., 4.), (36., 36.)), &Stroke::new(8.), color)
                    .composite(composite)
                    .draw();
                p.fill(Rect::new(50., 2., 70., 36.), &image)
                    .composite(composite)
                    .draw();
                let glyph = [imaging::record::Glyph { id, x: 0., y: 36. }];
                p.glyphs(font(), color)
                    .font_size(26.)
                    .transform(Affine::translate((74., 0.)))
                    .composite(composite)
                    .fill_glyphs(glyph);
                p.glyphs(font(), color)
                    .font_size(26.)
                    .transform(Affine::translate((99., 0.)))
                    .composite(composite)
                    .stroke_glyphs(&Stroke::new(2.), glyph);
            },
        );
        let pixels = renderer.render_source(&mut &scene, 128, 128).unwrap();
        for (i, name) in ["fill", "stroke", "image", "glyph", "glyph stroke"]
            .iter()
            .enumerate()
        {
            let peak = pixels
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(index, _)| index % 128 / 24 == i)
                .map(|(_, pixel)| pixel[3])
                .max()
                .unwrap();
            assert!(
                peak.abs_diff(expected) <= 1,
                "{name} peak {peak}, expected {expected} at brush {alpha}, draw {draw}, group {group}"
            );
        }
    }
}

fn descender(renderer: &mut dyn ImageRenderer, mode: GlyphPixelSnap, y: f64) -> RgbaImage {
    let id = skrifa::FontRef::new(font().data.as_ref())
        .unwrap()
        .charmap()
        .map('g')
        .unwrap()
        .to_u32();
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .glyphs(font(), Color::WHITE)
        .font_size(48.)
        .pixel_snap(mode)
        .transform(Affine::translate((5., y)))
        .fill_glyphs([imaging::record::Glyph { id, x: 0., y: 0. }]);
    renderer.render_source(&mut &scene, 64, 24).unwrap()
}

fn scroll_across_zero(renderer: &mut dyn ImageRenderer, exact: bool) {
    for mode in [GlyphPixelSnap::Baseline, GlyphPixelSnap::Hinted] {
        let before = descender(renderer, mode, -0.5);
        let after = descender(renderer, mode, 0.5);
        // The bottom of the descender is visible even with the baseline above
        // the viewport. Research Vello can change antialiased edge coverage
        // even between integer origins, so check placement on every renderer.
        let bottom = |image: &RgbaImage| {
            image
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .rposition(|p| p[3] >= 128)
                .expect("visible descender")
                / 64
        };
        assert_eq!(bottom(&before) + 1, bottom(&after), "{mode:?}");
        if exact {
            let row = 64 * 4;
            assert!(
                before.data[..before.data.len() - row] == after.data[row..],
                "one-pixel scroll changed {mode:?} text"
            );
        }
    }
}

fn baseline_snapping(renderer: &mut dyn ImageRenderer) {
    let mut render = |mode, y| {
        let mut scene = Scene::new();
        Painter::new(&mut scene)
            .glyphs(font(), Color::WHITE)
            .font_size(23.)
            .pixel_snap(mode)
            .transform(Affine::translate((16.25, 51.25)) * Affine::scale(1.5))
            .fill_glyphs([imaging::record::Glyph { id: 36, x: 0.5, y }]);
        renderer.render_source(&mut &scene, 128, 128).unwrap()
    };
    // 51.25 + 1.5 * 0.25 = 51.625, which snaps to 52 (run-space y=0.5).
    let aligned = render(GlyphPixelSnap::None, 0.5);
    let fractional = render(GlyphPixelSnap::None, 0.25);
    assert!(
        fractional != aligned,
        "fractional positions must move glyph coverage"
    );
    assert!(
        render(GlyphPixelSnap::Baseline, 0.25) == aligned,
        "baseline-only must preserve unhinted outlines and horizontal placement"
    );
    assert!(
        render(GlyphPixelSnap::Hinted, 0.25) == render(GlyphPixelSnap::Hinted, 0.5),
        "hinted baselines must snap"
    );
    assert!(
        render(GlyphPixelSnap::None, 0.25) == fractional,
        "snap state must not leak"
    );
}

macro_rules! backend_tests {
    ($backend:ident, $renderer:expr) => {
        mod $backend {
            use super::*;
            fn check(contract: fn(&mut dyn ImageRenderer)) {
                if let Some(mut renderer) = $renderer {
                    contract(&mut renderer);
                }
            }
            #[test]
            fn opacity_sources() {
                check(super::opacity_sources);
            }
            #[test]
            fn scroll_across_zero() {
                check(|renderer| {
                    super::scroll_across_zero(renderer, stringify!($backend) != "vello")
                });
            }
            #[test]
            fn baseline_snapping() {
                check(super::baseline_snapping);
            }
            #[test]
            fn brush_and_opacity() {
                check(super::brush_and_opacity);
            }
            #[test]
            fn hinted_axes() {
                check(|renderer| super::independent_axes(renderer, true));
            }
            #[test]
            fn unhinted_axes() {
                check(|renderer| super::independent_axes(renderer, false));
            }
            #[test]
            fn transformed_expansion() {
                check(super::transformed_expansion);
            }
        }
    };
}

#[cfg(feature = "tiny_skia")]
backend_tests!(tiny_skia, Some(imaging_tiny_skia::TinySkiaRenderer::new()));
#[cfg(feature = "vello_cpu")]
backend_tests!(
    vello_cpu,
    Some(imaging_vello_cpu::VelloCpuRenderer::new(128, 128))
);
#[cfg(feature = "skia")]
backend_tests!(skia, Some(imaging_skia::SkiaCpuRenderer::new()));

#[cfg(any(feature = "vello", feature = "vello_hybrid"))]
use imaging_snapshot_tests::gpu;

#[cfg(feature = "vello")]
backend_tests!(vello, gpu::vello());
#[cfg(feature = "vello_hybrid")]
backend_tests!(vello_hybrid, gpu::vello_hybrid());

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_subpixel_mask_is_independent_of_cache_history() {
    use imaging_tiny_skia::TinySkiaRenderer;
    let mut renderer = TinySkiaRenderer::new();
    let _ = descender(&mut renderer, GlyphPixelSnap::None, -0.5);
    let warm = descender(&mut renderer, GlyphPixelSnap::None, 0.5);
    let cold = descender(&mut TinySkiaRenderer::new(), GlyphPixelSnap::None, 0.5);
    assert!(
        warm == cold,
        "a glyph cached above the origin changed the next frame"
    );
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_reuses_only_the_requested_font_instance() {
    use imaging_tiny_skia::TinySkiaRenderer;

    let collection = include_bytes!("../../test_assets/fonts/NotoSans-RobotoFlex-test.ttc");
    let font = FontData::new(Blob::from(collection.to_vec()), 1);
    let draw = |coords: &[i16]| {
        let mut scene = Scene::new();
        Painter::new(&mut scene)
            .glyphs(&font, Color::BLACK)
            .font_size(42.0)
            .pixel_snap(GlyphPixelSnap::Hinted)
            .normalized_coords(coords)
            .transform(Affine::translate((4.0, 48.0)))
            .fill_glyphs([imaging::record::Glyph {
                id: 36,
                x: 0.0,
                y: 0.0,
            }]);
        scene
    };
    // The second axis of Roboto Flex is weight.
    let regular = draw(&[]);
    let bold = draw(&[0, 16_384]);
    let estimate = |scene: &Scene| {
        let PaintBoundsEstimate::Estimated(rect) = scene.estimate_paint_bounds().unwrap() else {
            panic!("expected an estimate for the variable face in the collection");
        };
        rect
    };
    assert_ne!(
        estimate(&regular),
        estimate(&bold),
        "glyph metrics must follow the weight axis"
    );
    let mut renderer = TinySkiaRenderer::new();
    let first = renderer.render_scene(&regular, 56, 56).unwrap();
    let expected = TinySkiaRenderer::new().render_scene(&bold, 56, 56).unwrap();
    assert!(first != expected, "weight must change the glyph");
    assert!(
        renderer.render_scene(&bold, 56, 56).unwrap() == expected,
        "reused renderer must respect weight"
    );
    assert!(
        renderer.render_scene(&regular, 56, 56).unwrap() == first,
        "switching back must recover the regular glyph"
    );
}
