// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Pixel contracts for SVG gradients, clipping, masking, filters, and group composition.

#![cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello",
    feature = "vello_hybrid"
))]

use imaging::{ImageRenderer, Painter, RgbaImage, record::Scene};
use kurbo::Affine;
use svg_imaging::{ParseOptions, RenderOptions, SvgDocument};

fn render(renderer: &mut dyn ImageRenderer, body: &str, transform: Affine) -> RgbaImage {
    let svg =
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='32' height='16'>{body}</svg>");
    let document = SvgDocument::from_str(&svg, &ParseOptions::default()).unwrap();
    let mut scene = Scene::new();
    let report = document
        .render(&mut Painter::new(&mut scene), &RenderOptions { transform })
        .unwrap();
    assert!(report.is_fully_supported(), "{report:?}");
    scene.validate().unwrap();
    renderer.render_source(&mut &scene, 32, 16).unwrap()
}

fn assert_alpha(image: &RgbaImage, expected: impl Fn(usize, usize) -> u8) {
    let (pixels, _) = image.data.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        let (x, y) = (index % 32, index / 32);
        let alpha = expected(x, y);
        assert!(
            pixel[3].abs_diff(alpha) <= 1,
            "alpha at ({x}, {y}): {pixel:?}, expected {alpha}"
        );
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn linear_light_gradient() {
    let image = render(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<defs><linearGradient id='g' color-interpolation='linearRGB'
                  gradientUnits='userSpaceOnUse' x1='0' x2='31'>
              <stop offset='0' stop-color='black'/>
              <stop offset='1' stop-color='white'/>
          </linearGradient></defs>
          <rect width='32' height='16' fill='url(#g)'/>",
        Affine::IDENTITY,
    );
    for (x, pixel) in (0_u16..32).zip(image.data.as_chunks::<4>().0) {
        let t = ((f64::from(x) + 0.5) / 31.0).min(1.0);
        let encoded = if t <= 0.003_130_8 {
            t * 12.92
        } else {
            1.055 * t.powf(1.0 / 2.4) - 0.055
        };
        let expected = (encoded * 255.0).round();
        assert!(
            pixel[..3]
                .iter()
                .all(|&value| (f64::from(value) - expected).abs() <= 1.0),
            "linear-light pixel at x={x}: {pixel:?}, expected {expected}"
        );
        assert_eq!(pixel[3], 255, "gradient should be opaque: {pixel:?}");
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn svg_gradient_interpolates_straight_color_with_varying_opacity() {
    let image = render(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<defs><linearGradient id='g' color-interpolation='linearRGB'
                  gradientUnits='userSpaceOnUse' x1='0' x2='31'>
              <stop offset='0' stop-color='red'/>
              <stop offset='1' stop-color='blue' stop-opacity='0'/>
          </linearGradient></defs>
          <rect width='32' height='16' fill='url(#g)'/>",
        Affine::IDENTITY,
    );
    let pixel = &image.data[15 * 4..16 * 4];
    let expected = [188, 0, 188, 128];
    assert!(
        pixel
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 2),
        "linear-light midpoint: {pixel:?}, expected {expected:?}"
    );
}

#[cfg(feature = "tiny_skia")]
#[test]
fn linear_light_gradient_keeps_authored_stop_on_short_segment() {
    let image = render(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<defs><linearGradient id='g' color-interpolation='linearRGB'
                  gradientUnits='userSpaceOnUse' x1='.5' x2='32.5'>
              <stop offset='0' stop-color='black'/>
              <stop offset='.5' stop-color='black'/>
              <stop offset='.50000762939453125' stop-color='white'/>
              <stop offset='1' stop-color='white'/>
          </linearGradient></defs>
          <rect width='32' height='16' fill='url(#g)'/>",
        Affine::IDENTITY,
    );
    let pixels = image.data.as_chunks::<4>().0;
    assert_eq!(pixels[16], [0, 0, 0, 255]);
    assert_eq!(pixels[17], [255, 255, 255, 255]);
}

#[cfg(any(
    feature = "tiny_skia",
    feature = "skia",
    feature = "vello_cpu",
    feature = "vello_hybrid"
))]
fn linear_luminance_mask(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs><mask id='m' maskUnits='userSpaceOnUse' x='0' y='0' width='32' height='16'
                  color-interpolation='linearRGB'>
            <rect width='8' height='16' fill='#808080'/>
            <rect x='8' width='8' height='16' fill='#808080' opacity='.5'/>
            <rect x='16' width='8' height='16' fill='red' opacity='.5'/>
        </mask></defs>
        <rect width='32' height='16' fill='white' mask='url(#m)'/>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, _| match x {
        0..8 => 55,
        8..16 => 28,
        16..24 => 27,
        _ => 0,
    });
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_linear_luminance_mask() {
    linear_luminance_mask(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}

#[cfg(feature = "skia")]
#[test]
fn skia_linear_luminance_mask() {
    linear_luminance_mask(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[cfg(feature = "vello_cpu")]
#[test]
fn vello_cpu_linear_luminance_mask() {
    linear_luminance_mask(&mut imaging_vello_cpu::VelloCpuRenderer::new(32, 16));
}

#[cfg(feature = "vello_hybrid")]
#[test]
fn hybrid_linear_luminance_mask() {
    if let Some(mut renderer) = gpu::vello_hybrid() {
        linear_luminance_mask(&mut renderer);
    }
}

fn transformed_clip(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs><clipPath id='c' transform='translate(1 1)'>
            <rect width='3' height='2'/>
         </clipPath></defs>
         <g transform='translate(3 1)' clip-path='url(#c)'>
            <rect width='12' height='8' fill='white'/>
         </g>",
        Affine::translate((4.0, 2.0)) * Affine::scale(2.0),
    );
    assert_alpha(&image, |x, y| {
        if (12..18).contains(&x) && (6..10).contains(&y) {
            255
        } else {
            0
        }
    });
}

fn shared_mask_transforms(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs><mask id='m' mask-type='alpha' maskUnits='userSpaceOnUse'
             x='0' y='0' width='6' height='6'>
            <rect width='10' height='10' fill='white'/>
         </mask></defs>
         <g transform='translate(4 2)' mask='url(#m)'>
            <rect width='10' height='10' fill='white'/>
         </g>
         <g transform='translate(20 2)' mask='url(#m)'>
            <rect width='10' height='10' fill='white'/>
         </g>",
        Affine::translate((1.0, 1.0)),
    );
    assert_alpha(&image, |x, y| {
        if ((5..11).contains(&x) || (21..27).contains(&x)) && (3..9).contains(&y) {
            255
        } else {
            0
        }
    });
}

fn object_bounding_box_effects(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs>
            <clipPath id='c' clipPathUnits='objectBoundingBox'>
                <rect x='0.25' width='0.5' height='1'/>
            </clipPath>
            <mask id='m' mask-type='alpha' maskContentUnits='objectBoundingBox'
                x='25%' y='25%' width='50%' height='50%'>
                <rect width='0.75' height='1' fill='white'/>
            </mask>
         </defs>
         <g transform='translate(4 2) scale(2)' mask='url(#m)' clip-path='url(#c)'>
            <rect x='2' y='1' width='8' height='4' fill='white'/>
         </g>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (12..20).contains(&x) && (6..10).contains(&y) {
            255
        } else {
            0
        }
    });
}

fn nested_masks(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs>
            <mask id='inner' mask-type='alpha' maskUnits='userSpaceOnUse'
                x='0' y='0' width='16' height='16'>
                <rect x='4' y='4' width='8' height='8' fill='white'/>
            </mask>
            <mask id='outer' mask-type='alpha' maskUnits='userSpaceOnUse'
                x='0' y='0' width='16' height='16'>
                <g mask='url(#inner)'>
                    <rect x='2' y='2' width='6' height='12' fill='white'/>
                </g>
            </mask>
         </defs>
         <rect width='16' height='16' fill='white' mask='url(#outer)'/>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (4..8).contains(&x) && (4..12).contains(&y) {
            255
        } else {
            0
        }
    });
}

fn referenced_masks(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs>
            <mask id='inner' mask-type='alpha' maskUnits='userSpaceOnUse'
                x='0' y='0' width='16' height='16'>
                <rect x='4' y='4' width='8' height='8' fill='white' opacity='0.5'/>
            </mask>
            <mask id='outer' mask='url(#inner)' mask-type='alpha'
                maskUnits='userSpaceOnUse' x='0' y='0' width='16' height='16'>
                <rect x='2' y='2' width='6' height='12' fill='white' opacity='0.5'/>
            </mask>
         </defs>
         <rect width='16' height='16' fill='white' mask='url(#outer)'/>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (4..8).contains(&x) && (4..12).contains(&y) {
            64
        } else {
            0
        }
    });
}

fn nested_svg_masks(renderer: &mut dyn ImageRenderer) {
    use std::fmt::Write as _;
    let nested = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'>
        <defs><mask id='m' mask-type='alpha' maskUnits='userSpaceOnUse'
            x='0' y='0' width='8' height='8'>
            <rect x='2' width='4' height='8' fill='white'/>
        </mask></defs><rect width='8' height='8' fill='white' mask='url(#m)'/>
        </svg>";
    let mut encoded = String::new();
    for byte in nested.bytes() {
        write!(encoded, "%{byte:02X}").unwrap();
    }
    let body = format!(
        "<defs><mask id='m' mask-type='alpha' maskUnits='userSpaceOnUse'
            x='0' y='0' width='32' height='16'>
            <rect width='32' height='16' fill='white'/>
         </mask></defs><g mask='url(#m)'>
            <image x='4' y='2' width='8' height='8' href='data:image/svg+xml,{encoded}'/>
            <image x='20' y='2' width='8' height='8' href='data:image/svg+xml,{encoded}'/>
         </g>"
    );
    let image = render(renderer, &body, Affine::IDENTITY);
    assert_alpha(&image, |x, y| {
        if ((6..10).contains(&x) || (22..26).contains(&x)) && (2..10).contains(&y) {
            255
        } else {
            0
        }
    });
}

fn compound_clip(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs><clipPath id='c'>
            <path clip-rule='evenodd' d='M2 2H12V14H2Z M4 4H10V12H4Z'/>
            <path clip-rule='nonzero' d='M6 6H16V10H6Z'/>
         </clipPath></defs>
         <rect width='32' height='16' fill='white' clip-path='url(#c)'/>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        let ring = (2..12).contains(&x)
            && (2..14).contains(&y)
            && !((4..10).contains(&x) && (4..12).contains(&y));
        let bar = (6..16).contains(&x) && (6..10).contains(&y);
        if ring || bar { 255 } else { 0 }
    });
}

fn overlapping_clip_children(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs><clipPath id='c'>
            <path d='M2 2H12V14H2Z'/>
            <path d='M6 4V12H16V4Z'/>
         </clipPath></defs>
         <rect width='32' height='16' fill='white' clip-path='url(#c)'/>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if ((2..12).contains(&x) && (2..14).contains(&y))
            || ((6..16).contains(&x) && (4..12).contains(&y))
        {
            255
        } else {
            0
        }
    });
}

fn clipped_clip_child(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs>
            <clipPath id='inner'><rect x='4' y='2' width='8' height='8'/></clipPath>
            <clipPath id='outer'>
                <rect x='2' y='2' width='6' height='12' clip-path='url(#inner)'/>
                <rect x='14' y='4' width='4' height='4'/>
            </clipPath>
         </defs>
         <g transform='translate(2 0)'><rect width='24' height='16' fill='white'
             clip-path='url(#outer)'/></g>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if ((6..10).contains(&x) && (2..10).contains(&y))
            || ((16..20).contains(&x) && (4..8).contains(&y))
        {
            255
        } else {
            0
        }
    });
}

fn clipped_group_blend(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs>
            <clipPath id='inner'><rect x='2' y='2' width='12' height='12'/></clipPath>
            <clipPath id='outer' clip-path='url(#inner)'>
                <rect width='10' height='16'/><rect x='6' width='10' height='16'/>
            </clipPath>
            <mask id='m' mask-type='alpha' maskUnits='userSpaceOnUse'
                x='0' y='0' width='16' height='16'>
                <rect width='16' height='16' fill='white'/>
            </mask>
         </defs>
         <rect width='32' height='16' fill='blue'/>
         <g clip-path='url(#outer)' mask='url(#m)' opacity='0.5'
             style='mix-blend-mode:multiply'>
             <rect width='16' height='16' fill='red'/>
         </g>",
        Affine::IDENTITY,
    );
    let (pixels, _) = image.data.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        let (x, y) = (index % 32, index / 32);
        let blue = if (2..14).contains(&x) && (2..14).contains(&y) {
            127
        } else {
            255
        };
        assert_eq!(&pixel[..2], &[0, 0], "group blend at ({x}, {y})");
        assert!(
            pixel[2].abs_diff(blue) <= 1,
            "group blend at ({x}, {y}): {pixel:?}"
        );
        assert_eq!(pixel[3], 255, "opaque backdrop at ({x}, {y})");
    }
}

fn clipped_opacity(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<defs><clipPath id='c'><rect x='2' y='2' width='12' height='12'/></clipPath></defs>
         <g clip-path='url(#c)' opacity='0.5'><rect width='16' height='16' fill='white'/></g>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (2..14).contains(&x) && (2..14).contains(&y) {
            128
        } else {
            0
        }
    });
}

fn isolated_blending(renderer: &mut dyn ImageRenderer) {
    let image = render(
        renderer,
        "<rect width='32' height='16' fill='blue'/>
         <g style='isolation:isolate'>
            <rect width='16' height='16' fill='red' style='mix-blend-mode:multiply'/>
         </g>",
        Affine::IDENTITY,
    );
    let (pixels, _) = image.data.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        let expected = if index % 32 < 16 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        };
        assert_eq!(*pixel, expected, "isolated blend at pixel {index}");
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn transformed_filter_chain_crops_each_stage() {
    let mut renderer = imaging_tiny_skia::TinySkiaRenderer::new();
    let image = render(
        &mut renderer,
        "<defs>
            <filter id='first' filterUnits='userSpaceOnUse' x='2' y='1' width='12' height='6'>
                <feOffset dx='3'/>
            </filter>
            <filter id='second' filterUnits='userSpaceOnUse' x='6' y='1' width='12' height='6'>
                <feOffset in='SourceGraphic' dx='3'/>
            </filter>
         </defs>
         <g transform='translate(1 0)' filter='url(#first) url(#second)'>
            <rect width='8' height='6' fill='white'/>
         </g>",
        Affine::translate((0.0, 2.0)) * Affine::scale(2.0),
    );
    assert_alpha(&image, |x, y| {
        if (20..30).contains(&x) && (4..14).contains(&y) {
            255
        } else {
            0
        }
    });
}

#[cfg(any(feature = "tiny_skia", feature = "skia"))]
fn offset_crops_its_result(renderer: &mut dyn ImageRenderer, previous: &str) {
    let image = render(
        renderer,
        &format!(
            "<defs>
                <filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='16' height='16'>
                    {previous}
                    <feOffset dx='2' x='5' y='4' width='2' height='2'/>
                </filter>
             </defs>
             <rect x='4' y='4' width='2' height='2' fill='white' filter='url(#f)'/>"
        ),
        Affine::IDENTITY,
    );
    // The offset moves x=4..6 to x=6..8, then the primitive crops it to x=5..7.
    assert_alpha(&image, |x, y| {
        if x == 6 && (4..6).contains(&y) {
            255
        } else {
            0
        }
    });
}

#[cfg(feature = "tiny_skia")]
#[test]
fn linear_offset_crops_its_result() {
    offset_crops_its_result(&mut imaging_tiny_skia::TinySkiaRenderer::new(), "");
}

#[cfg(feature = "skia")]
#[test]
fn graph_offset_crops_its_result() {
    offset_crops_its_result(
        &mut imaging_skia::SkiaCpuRenderer::new(),
        "<feColorMatrix type='saturate' values='1'/>",
    );
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_graph_offset_crops_its_result() {
    offset_crops_its_result(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<feColorMatrix type='saturate' values='1'/>",
    );
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_filter_graph_composites_a_branched_shadow() {
    let image = render(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<defs><filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='16' height='16'>
            <feOffset in='SourceAlpha' dx='4' result='shifted'/>
            <feFlood flood-color='blue' result='blue'/>
            <feComposite in='blue' in2='shifted' operator='in' result='shadow'/>
            <feMerge><feMergeNode in='shadow'/><feMergeNode in='SourceGraphic'/></feMerge>
        </filter></defs>
        <rect x='2' y='3' width='3' height='4' fill='red' filter='url(#f)'/>",
        Affine::IDENTITY,
    );
    let pixels = image.data.as_chunks::<4>().0;
    for (index, pixel) in pixels.iter().enumerate() {
        let (x, y) = (index % 32, index / 32);
        let expected = match (x, y) {
            (2..=4, 3..=6) => [255, 0, 0, 255],
            (6..=8, 3..=6) => [0, 0, 255, 255],
            _ => [0; 4],
        };
        assert_eq!(*pixel, expected, "color at ({x}, {y})");
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_filter_graph_places_a_retained_image() {
    let image = render(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<defs><rect id='image' width='2' height='3' fill='red'/>
            <filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='24' height='12'>
                <feImage href='#image' x='10' y='6' width='8' height='6'/>
            </filter>
        </defs>
        <g transform='translate(2 3)' filter='url(#f)'><rect width='16' height='8'/></g>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (12..14).contains(&x) && (9..12).contains(&y) {
            255
        } else {
            0
        }
    });
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_filter_graph_rotates_the_offset_with_the_group() {
    let image = render(
        &mut imaging_tiny_skia::TinySkiaRenderer::new(),
        "<defs><filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='12' height='7'>
            <feColorMatrix type='saturate' values='1'/>
            <feOffset dx='3'/>
        </filter></defs>
        <g transform='translate(18 2) rotate(90)' filter='url(#f)'>
            <rect x='1' y='1' width='3' height='2' fill='white'/>
        </g>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (15..17).contains(&x) && (6..9).contains(&y) {
            255
        } else {
            0
        }
    });
}

#[cfg(feature = "tiny_skia")]
#[test]
fn flood_and_offset_apply_before_group_clip_mask_and_opacity() {
    let mut renderer = imaging_tiny_skia::TinySkiaRenderer::new();
    let image = render(
        &mut renderer,
        "<defs>
            <filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='13' height='16'>
                <feFlood x='5' y='2' width='12' height='12' flood-color='white'/>
                <feOffset dx='3'/>
            </filter>
            <clipPath id='c'><rect x='6' y='3' width='8' height='9'/></clipPath>
            <mask id='m' mask-type='alpha' maskUnits='userSpaceOnUse'
                  x='0' y='0' width='32' height='16'>
                <rect x='7' width='12' height='16'/>
            </mask>
         </defs>
         <g filter='url(#f)' clip-path='url(#c)' mask='url(#m)' opacity='.5'>
            <rect x='1' width='2' height='1'/>
         </g>",
        Affine::IDENTITY,
    );
    assert_alpha(&image, |x, y| {
        if (8..13).contains(&x) && (3..12).contains(&y) {
            128
        } else {
            0
        }
    });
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
            fn transformed_clip() {
                check(super::transformed_clip);
            }
            #[test]
            fn shared_mask_transforms() {
                check(super::shared_mask_transforms);
            }
            #[test]
            fn object_bounding_box_effects() {
                check(super::object_bounding_box_effects);
            }
            #[test]
            fn nested_masks() {
                check(super::nested_masks);
            }
            #[test]
            fn referenced_masks() {
                check(super::referenced_masks);
            }
            #[test]
            fn nested_svg_masks() {
                check(super::nested_svg_masks);
            }
            #[test]
            fn compound_clip() {
                check(super::compound_clip);
            }
            #[test]
            fn overlapping_clip_children() {
                check(super::overlapping_clip_children);
            }
            #[test]
            fn clipped_clip_child() {
                check(super::clipped_clip_child);
            }
            #[test]
            fn clipped_group_blend() {
                check(super::clipped_group_blend);
            }
            #[test]
            fn clipped_opacity() {
                check(super::clipped_opacity);
            }
            #[test]
            fn isolated_blending() {
                check(super::isolated_blending);
            }
        }
    };
}

#[cfg(feature = "tiny_skia")]
backend_tests!(tiny_skia, Some(imaging_tiny_skia::TinySkiaRenderer::new()));
#[cfg(feature = "vello_cpu")]
backend_tests!(
    vello_cpu,
    Some(imaging_vello_cpu::VelloCpuRenderer::new(32, 16))
);
#[cfg(feature = "skia")]
backend_tests!(skia, Some(imaging_skia::SkiaCpuRenderer::new()));

#[cfg(any(feature = "vello", feature = "vello_hybrid"))]
use imaging_snapshot_tests::gpu;

#[cfg(feature = "vello")]
backend_tests!(vello, gpu::vello());
#[cfg(feature = "vello_hybrid")]
backend_tests!(vello_hybrid, gpu::vello_hybrid());
