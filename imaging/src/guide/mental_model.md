# Mental model

`imaging` defines a common vocabulary for 2D drawing. A [`crate::Painter`] emits borrowed
commands into a [`crate::PaintSink`]. The sink can be a renderer, a backend-native recorder,
a retained scene, or a tool that inspects commands.

```text
Painter → PaintSink → renderer or other streaming consumer
                    → record::Scene → validate, diagnose, or replay
                                    → .imgscene capture → inspect, validate, or render
```

## Stream commands

Give a sink to [`crate::Painter::new`] to draw directly into that target. A
[`crate::validation::ValidatingSink`] can check commands while forwarding them to another sink.
A [`crate::diagnostics::DiagnosingSink`] can report advisory findings as commands pass through.

## Keep a recording

Use a [`crate::record::Scene`] as the sink to keep an owned recording for caching, tests,
inspection, or rendering later. [`crate::record::Scene::validate`] checks the scene's structure
and payloads, including balanced scopes and valid resource references.
[`crate::record::Scene::diagnose`] reports suspicious patterns, such as an empty clip or a fully
transparent draw. [`crate::record::replay`] sends the recording to another sink.

Use [`crate::with_context!`] for a labeled scope with a source location, or
[`crate::Painter::with_context_ref`] for typed context such as a widget ID or child index.
Validation errors and diagnostics can report the active scopes. Context is also preserved
when you [capture a recording](crate::guide::captures).

## Composite recordings directly

A [`crate::RenderSource`] closure can draw a frame from cached scenes without recording
a second copy. For example, draw a panel at the window scale and fade its contents as
one isolated group. In `scale * placement`, placement acts first, so the window
scale also applies to the layer's translation.

```rust
use imaging::{GroupRef, PaintSink, Painter, kurbo::Affine, record::Scene};

# let panel = Scene::new();
let scale = Affine::scale(2.0);
let placement = Affine::translate((12.0, 8.0));
let mut frame = |sink: &mut dyn PaintSink| {
    let mut painter = Painter::new(sink);
    painter.with_group(GroupRef::opacity(0.6), |p| {
        p.replay_transformed(&panel, scale * placement);
    });
};
# fn accepts_source(_: &mut dyn imaging::RenderSource) {}
# accepts_source(&mut frame);
```

Pass `&mut frame` to the renderer in place of a combined scene. To include a background,
paint it before the group. An immediate source is checked as it paints. Use a retained
scene when the complete frame needs validation before drawing starts.

## Repeat a scene as a brush

Use [`crate::Pattern`] to repeat a tile across a fill, stroke or glyph run.
The tile rectangle clips the recorded content and sets the repeat period. Change the
brush transform to position the grid independently of the geometry. A capture keeps
the original scene, so replay can choose the tile resolution at the new scale.

Skia uses a repeating picture shader. TinySkia rasterizes one tile at the draw scale.
The three Vello adapters use Vello CPU to prepare a repeating image. These raster
paths limit each tile axis to 4096 device pixels. A Vello GPU texture cannot be
sampled by Vello CPU inside a tile. Capture its pixels first to replay it as a raster.

## Choose bounds for the task

Use [`crate::record::Scene::paint_bounds`] to find the geometric extent of a recording.
Keep scenes with unknown bounds when culling. Allow for device-space rounding and
antialiasing, and account separately for filter inputs outside the output region.

For a preview or inspection, [`crate::record::Scene::estimate_paint_bounds`] also
estimates the spread of blurs and soft shadows. Enable the `glyph-bounds` feature on
`imaging` to include glyph ink at the recorded font size and variation settings.
Rendered pixels can fall outside an estimate.

## Check the drawing and the renderer

A valid scene can ask for a filter that a backend does not support or reference an external image
whose binding is missing. These failures surface when that backend renders the drawing.
Check the [backend map](crate::guide::backends) when choosing a renderer.

## Apply effects to a group

A clip limits where its contents can draw. Use [`crate::Painter::with_group`] with a
[`crate::GroupRef`] when opacity, blending, or a filter should apply to the combined result.
Use [`crate::GroupRef::with_filters`] for a sequence of effects or
[`crate::GroupRef::with_filter_graph`] for effects with branching inputs.
A primitive's `working_region` limits the pixels it can read and write.
Its `output_region` crops only the result. For example, to blur an image and
show just the middle, crop the output. Restricting the input as well can
change pixels near the crop edges.

To mask combined
content, use [`crate::Painter::with_masked_group`] with a drawing that supplies alpha or
luminance. Check backend support before relying on a particular effect or mask mode.

To blur the drawing behind a panel and keep the panel's contents sharp, use
[`crate::GroupRef::with_backdrop_filters`]. For branching effects, use
[`crate::GroupRef::with_backdrop_filter_graph`]. Skia and tiny-skia with `std` sample the immediate
parent layer when the group opens. The group's isolated clip limits where the result
appears. When culling earlier draws, keep pixels outside the panel that the blur
can sample, even if the panel fills the viewport.

```rust
use imaging::{ClipRef, Filter, GroupRef, Painter, record::Scene};
use imaging::kurbo::Rect;
use imaging::peniko::Color;

let mut scene = Scene::new();
let mut painter = Painter::new(&mut scene);
painter.fill_rect(Rect::new(0., 0., 50., 60.), Color::BLACK);
painter.fill_rect(Rect::new(50., 0., 100., 60.), Color::WHITE);
let panel = Rect::new(20., 10., 80., 50.);
painter.with_group(
    GroupRef::new()
        .with_clip(ClipRef::fill(panel))
        .with_backdrop_filters(&[Filter::blur(4.)]),
    |p| p.fill_rect(Rect::new(48., 20., 52., 40.), Color::WHITE),
);
```
