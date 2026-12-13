// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![allow(
    missing_docs,
    reason = "Integration-test crate; these conformance specs are not public API docs."
)]

use imaging::{
    BlurredRoundedRect, Composite, Filter, GroupRef, PaintSink, Painter,
    filter::{
        FilterColorSpace, FilterGraph, FilterGraphError, FilterId, FilterInput, FilterPrimitive,
        FilterPrimitiveKind,
    },
    peniko::{Color, Gradient, color::parse_color},
    record::Scene,
    validation::{ValidatingSink, ValidationErrorKind},
};
use kurbo::{Affine, Rect, Vec2};

const RECT: Rect = Rect::new(0.0, 0.0, 4.0, 4.0);

fn rejected(paint: impl Fn(&mut dyn PaintSink)) -> ValidationErrorKind {
    let mut scene = Scene::new();
    paint(&mut scene);
    let retained = scene.validate().unwrap_err();

    let mut sink = ValidatingSink::new(Scene::new());
    paint(&mut sink);
    assert_eq!(
        sink.finish().unwrap_err(),
        retained,
        "streaming and retained errors must agree"
    );
    assert!(
        sink.inner().is_empty(),
        "invalid paint must not be forwarded"
    );
    retained.kind
}

#[test]
fn rejects_non_finite_solid_and_blurred_rect_colors() {
    let color = Color::new([0.0, 0.0, 0.0, f32::INFINITY]);
    assert_eq!(
        rejected(|sink| Painter::new(sink).fill_rect(RECT, color)),
        ValidationErrorKind::NonFinite {
            what: "Brush::Solid::color"
        },
    );
    assert_eq!(
        rejected(|sink| {
            sink.blurred_rounded_rect(BlurredRoundedRect {
                transform: Affine::IDENTITY,
                rect: RECT,
                color,
                radius: 1.0,
                std_dev: 1.0,
                composite: Composite::default(),
            });
        }),
        ValidationErrorKind::NonFinite {
            what: "BlurredRoundedRect::color"
        },
    );
}

#[test]
fn rejects_non_finite_gradient_storage_even_for_a_missing_component() {
    let missing_red = parse_color("color(srgb none 0.2 0.3)").unwrap();
    let mut gradient = Gradient::new_linear((0.0, 0.0), (4.0, 0.0))
        .with_stops([(0.0, Color::BLACK.into()), (1.0, missing_red)]);
    assert!(gradient.stops[1].color.flags.missing().contains(0));
    gradient.stops[1].color.components[0] = f32::NAN;

    let kind = rejected(|sink| Painter::new(sink).fill(RECT, &gradient).draw());
    assert!(
        matches!(
            kind,
            ValidationErrorKind::NonFiniteGradientStopColor {
                stop: 1,
                component: 0,
                ..
            }
        ),
        "unexpected error {kind:?}"
    );
}

#[test]
fn accepts_css_missing_components_and_finite_extended_colors() {
    let missing_red = parse_color("color(srgb none 0.2 0.3)").unwrap();
    let extended = Color::new([-0.25, 1.25, 0.5, 1.25]);
    assert!(missing_red.flags.missing().contains(0));
    assert_eq!(missing_red.components[0], 0.0);
    let gradient = Gradient::new_linear((0.0, 0.0), (4.0, 0.0))
        .with_stops([(0.0, missing_red), (1.0, extended.into())]);
    let mut streamed = ValidatingSink::new(Scene::new());
    let mut painter = Painter::new(&mut streamed);
    painter.fill_rect(RECT, extended);
    painter.fill(RECT, &gradient).draw();
    assert_eq!(streamed.finish(), Ok(()));
    assert_eq!(streamed.inner().validate(), Ok(()));
}

#[test]
fn rejects_non_finite_flood_and_shadow_colors_in_chains_and_graphs() {
    let color = Color::new([0.0, f32::NEG_INFINITY, 0.0, 1.0]);
    for (filter, kind) in [
        (Filter::flood(color), FilterPrimitiveKind::Flood { color }),
        (
            Filter::DropShadow {
                dx: 0.0,
                dy: 0.0,
                std_deviation_x: 1.0,
                std_deviation_y: 1.0,
                color,
            },
            FilterPrimitiveKind::DropShadow {
                input: FilterInput::SourceGraphic,
                offset: Vec2::ZERO,
                std_deviation: Vec2::new(1.0, 1.0),
                color,
            },
        ),
    ] {
        let filters = [filter];
        let error = rejected(|sink| {
            Painter::new(sink).with_group(GroupRef::new().with_filters(&filters), |_| {});
        });
        assert_eq!(error, ValidationErrorKind::InvalidFilter);

        let graph = FilterGraph {
            region: RECT,
            primitives: vec![FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind,
            }],
            output: FilterInput::Result(FilterId(0)),
        };
        let error = rejected(|sink| {
            Painter::new(sink).with_group(GroupRef::new().with_filter_graph(&graph), |_| {});
        });
        assert_eq!(
            error,
            ValidationErrorKind::InvalidFilterGraph(FilterGraphError::InvalidParameters(FilterId(
                0
            )))
        );
    }
}
