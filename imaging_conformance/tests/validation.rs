// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![allow(
    missing_docs,
    reason = "Integration-test crate; these conformance specs are not public API docs."
)]

use imaging::{
    ClipRef, ContextRef, PaintSink, Painter, SourceLocationRef,
    peniko::Color,
    record::{ContextNote, Geometry, Group, ResolvedSourceLocation, Scene},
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
                ContextNote {
                    label: "window".into(),
                    source: Some(ResolvedSourceLocation {
                        file: "app.rs".into(),
                        line: 10,
                        column: 5,
                    }),
                },
                ContextNote {
                    label: "widget=7".into(),
                    source: None,
                },
            ],
        }
    );
}
