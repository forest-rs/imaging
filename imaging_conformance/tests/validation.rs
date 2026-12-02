// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![allow(
    missing_docs,
    reason = "Integration-test crate; these conformance specs are not public API docs."
)]

use imaging::{
    ClipRef, Composite, ContextRef, PaintSink, Painter, SourceLocationRef,
    peniko::{BlendMode, Color},
    record::{ContextNote, Geometry, Group, Scene},
    validation::{ValidatingSink, ValidationError, ValidationErrorKind},
};
use imaging_conformance::{assert_validate_err, assert_validate_ok};
use kurbo::{Affine, Rect};

fn unit_rect() -> Geometry {
    Geometry::Rect(Rect::new(0.0, 0.0, 10.0, 10.0))
}

#[test]
fn balanced_clip_group_scene_validates() {
    let mut scene = Scene::new();
    scene.push_clip(ClipRef::fill(unit_rect()).to_owned());
    scene.push_group(Group::default());
    scene.pop_group();
    scene.pop_clip();

    assert_validate_ok(&scene);
}

#[test]
fn unbalanced_pop_clip_reports_empty_context_stack() {
    let mut scene = Scene::new();
    scene.pop_clip();

    assert_validate_err(
        &scene,
        ValidationError::new(ValidationErrorKind::UnbalancedPopClip),
    );
}

#[test]
fn retained_and_streaming_errors_agree_on_draws_and_their_context() {
    let paint = |sink: &mut dyn PaintSink| {
        let mut painter = Painter::new(sink);
        painter.with_context(
            "window",
            Some(SourceLocationRef::new("app.rs", 10, 5)),
            |painter| {
                painter.with_context_ref(ContextRef::widget(7, None), |painter| {
                    painter
                        .fill(Rect::new(0.0, 0.0, 4.0, 4.0), Color::BLACK)
                        .transform(Affine::scale(f64::NAN))
                        .draw();
                });
            },
        );
    };

    let mut scene = Scene::new();
    paint(&mut scene);
    let error = scene.validate().unwrap_err();
    let mut streaming = ValidatingSink::new(Scene::new());
    paint(&mut streaming);
    assert_eq!(streaming.finish(), Err(error.clone()));

    assert_eq!(
        error,
        ValidationError {
            kind: ValidationErrorKind::NonFinite {
                what: "Draw::Fill::transform",
            },
            contexts: vec![
                ContextNote::from(ContextRef::label(
                    "window",
                    Some(SourceLocationRef::new("app.rs", 10, 5))
                )),
                ContextNote::from(ContextRef::widget(7, None)),
            ],
        }
    );
}

#[test]
fn composite_alpha_errors_preserve_the_rejected_value() {
    let nan = f32::from_bits(0x7fc0_0042);
    let other_nan = f32::from_bits(0x7fc0_0043);
    for alpha in [
        -0.25,
        1.25,
        f32::NEG_INFINITY,
        f32::INFINITY,
        nan,
        other_nan,
    ] {
        let paint = |sink: &mut dyn PaintSink| {
            Painter::new(sink)
                .fill(Rect::new(0.0, 0.0, 1.0, 1.0), Color::WHITE)
                .composite(Composite::new(BlendMode::default(), alpha))
                .draw();
        };
        let mut scene = Scene::new();
        paint(&mut scene);
        let error = scene.validate().unwrap_err();
        let mut stream = ValidatingSink::new(Scene::new());
        paint(&mut stream);
        assert_eq!(stream.finish(), Err(error.clone()));

        let ValidationErrorKind::InvalidAlpha { value } = error.kind else {
            panic!("unexpected validation error: {error}");
        };
        assert_eq!(value.get().to_bits(), alpha.to_bits());
        assert_eq!(
            error.to_string(),
            format!("validation failed: composite alpha {alpha} must be finite and in 0..=1")
        );
    }
    assert_ne!(
        ValidationErrorKind::InvalidAlpha { value: nan.into() },
        ValidationErrorKind::InvalidAlpha {
            value: other_nan.into()
        }
    );
}
