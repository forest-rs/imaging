// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![allow(
    missing_docs,
    reason = "Integration-test crate; these conformance specs are not public API docs."
)]

use imaging::{
    ContextKindRef, ContextRef, ContextValueRef, GroupRef, PaintSink, Painter, SourceLocationRef,
    diagnostics::{DiagnosingSink, DiagnosticKind},
    record::{ContextNote, Scene},
    validation::{ValidatingSink, ValidationError, ValidationErrorKind},
};
use imaging_conformance::assert_validate_ok;

#[test]
fn unclosed_context_reports_label_and_source() {
    let mut scene = Scene::new();
    scene.push_context(
        "toolbar/button",
        Some(SourceLocationRef::new("widgets.rs", 7, 3)),
    );

    assert_eq!(
        scene.validate(),
        Err(ValidationError {
            kind: ValidationErrorKind::UnclosedContexts { depth: 1 },
            contexts: vec![ContextNote::from(ContextRef::label(
                "toolbar/button",
                Some(SourceLocationRef::new("widgets.rs", 7, 3))
            ))],
        }),
    );
}

#[test]
fn with_context_macro_produces_balanced_scene() {
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);

    imaging::with_context!(painter, "toolbar/button", |p| {
        let _ = p;
    });

    assert_validate_ok(&scene);
}

#[test]
fn findings_own_the_widget_and_phase_after_the_paint_source_is_dropped() {
    let (finding, error) = {
        let label = String::from("widget=42");
        let phase = String::from("paint");
        let file = String::from("widget.rs");
        let annotate = |sink: &mut dyn PaintSink| {
            sink.push_context(ContextRef::label(&label, None));
            sink.push_context(ContextRef::widget(42, None));
            sink.push_context(ContextRef::named_str(
                "phase",
                &phase,
                Some(SourceLocationRef::new(&file, 3, 7)),
            ));
        };

        let mut diagnosing = DiagnosingSink::new(Scene::new());
        annotate(&mut diagnosing);
        diagnosing.push_group(GroupRef::new());
        diagnosing.pop_group();
        for _ in 0..3 {
            diagnosing.pop_context();
        }
        let (scene, streamed) = diagnosing.into_inner();
        scene.validate().unwrap();
        let retained = scene.diagnose();
        assert_eq!(streamed, retained);
        let finding = retained.into_iter().next().unwrap();
        assert_eq!(finding.kind, DiagnosticKind::EmptyGroup);

        let mut validating = ValidatingSink::new(Scene::new());
        annotate(&mut validating);
        validating.pop_clip();
        (finding, validating.finish().unwrap_err())
    };

    assert_eq!(error.kind, ValidationErrorKind::UnbalancedPopClip);
    assert_eq!(finding.contexts, error.contexts);
    let notes = &error.contexts;
    assert_eq!(notes.len(), 3);
    assert_eq!(notes[0].as_ref(), ContextRef::label("widget=42", None));
    assert_eq!(notes[1].as_ref(), ContextRef::widget(42, None));
    assert_eq!(
        notes[2].as_ref(),
        ContextRef::named_str(
            "phase",
            "paint",
            Some(SourceLocationRef::new("widget.rs", 3, 7))
        )
    );
    assert_ne!(notes[0], notes[1]);
    assert_eq!(notes[0].to_string(), notes[1].to_string());
    assert_eq!(
        error.to_string(),
        "validation failed: pop_clip without matching push_clip in widget=42 > widget=42 > phase=paint (widget.rs:3:7)"
    );
}

#[test]
fn context_notes_preserve_every_kind_and_value_combination() {
    for kind in [
        ContextKindRef::Label,
        ContextKindRef::Widget,
        ContextKindRef::ChildIndex,
        ContextKindRef::Slot,
        ContextKindRef::Named("widget"),
    ] {
        for value in [
            ContextValueRef::Str("42"),
            ContextValueRef::U64(u64::MAX),
            ContextValueRef::I64(i64::MIN),
            ContextValueRef::Usize(usize::MAX),
            ContextValueRef::Bool(false),
        ] {
            let context = ContextRef::new(kind, value, None);
            assert_eq!(ContextNote::from(context).as_ref(), context);
        }
    }
}
