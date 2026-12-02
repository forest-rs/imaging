// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Gradient stop validation through retained and streaming paint.

use imaging::{
    PaintSink, Painter,
    peniko::{Color, Gradient},
    record::Scene,
    validation::{ValidatingSink, ValidationDecision, ValidationErrorKind},
};
use kurbo::Rect;

fn gradient<const N: usize>(offsets: [f32; N]) -> Gradient {
    Gradient::new_linear((0.0, 0.0), (4.0, 0.0))
        .with_stops(offsets.map(|offset| (offset, Color::BLACK)))
}

fn validate(gradient: &Gradient) -> Result<(), ValidationErrorKind> {
    let paint = |sink: &mut dyn PaintSink| {
        Painter::new(sink).fill_rect(Rect::new(0.0, 0.0, 4.0, 4.0), gradient);
    };
    let mut scene = Scene::new();
    paint(&mut scene);
    let expected = scene.validate();

    let mut violations = 0;
    let mut continuing = ValidatingSink::with_hook(Scene::new(), |error| {
        violations += 1;
        assert_eq!(
            Some(error),
            expected.as_ref().err(),
            "the hook must see the retained error"
        );
        ValidationDecision::Continue
    });
    paint(&mut continuing);
    assert_eq!(
        continuing.finish(),
        expected,
        "streaming and retained results must agree"
    );
    assert_eq!(
        continuing.inner().commands().len(),
        1,
        "Continue must forward the draw"
    );
    assert_eq!(
        violations,
        usize::from(expected.is_err()),
        "report only the first gradient violation"
    );
    expected.map_err(|error| error.kind)
}

#[test]
fn reports_the_offset_and_stop_that_failed() {
    assert_eq!(
        validate(&gradient([])),
        Err(ValidationErrorKind::EmptyGradientStops)
    );
    for (offsets, index) in [
        ([-0.25, 0.5, 1.0], 0),
        ([0.0, 0.5, 1.25], 2),
        ([0.0, f32::INFINITY, 1.0], 1),
        ([0.0, f32::from_bits(0x7fc0_0042), 1.0], 1),
    ] {
        let err = validate(&gradient(offsets)).unwrap_err();
        let ValidationErrorKind::InvalidGradientStopOffset { stop, offset, .. } = err else {
            panic!("unexpected error: {err}");
        };
        assert_eq!(stop, index);
        assert_eq!(offset.get().to_bits(), offsets[index].to_bits());
        assert_eq!(
            err.to_string(),
            format!("gradient stop[{index}] offset {offset} must be finite and in 0..=1")
        );
    }
}

#[test]
fn resolves_competing_errors_in_the_existing_order() {
    let mut stops = gradient([-0.25, 0.75, 0.5, f32::NAN]);
    stops.stops[2].color.components[3] = f32::INFINITY;
    assert!(matches!(
        validate(&stops),
        Err(ValidationErrorKind::NonFiniteGradientStopColor {
            stop: 2,
            component: 3,
            ..
        })
    ));
    stops.stops[2].offset = f32::INFINITY;
    assert!(matches!(
        validate(&stops),
        Err(ValidationErrorKind::InvalidGradientStopOffset { stop: 2, .. })
    ));

    let err = validate(&gradient([-0.25, 0.75, 0.5, 0.25])).unwrap_err();
    assert!(matches!(
        err,
        ValidationErrorKind::GradientStopsOutOfOrder { stop: 2, offset, previous_offset, .. }
            if offset == 0.5.into() && previous_offset == 0.75.into()
    ));
    assert_eq!(
        err.to_string(),
        "gradient stop[2] at 0.5 precedes stop[1] at 0.75"
    );
}

#[test]
fn accepts_single_and_repeated_interior_stops() {
    assert_eq!(validate(&gradient([0.5])), Ok(()));
    let mut hard_stop = gradient([0.25, 0.5, 0.5, 0.75]);
    hard_stop.stops[2].color = Color::WHITE.into();
    assert_eq!(validate(&hard_stop), Ok(()));
}
