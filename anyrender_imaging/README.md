# `anyrender_imaging`

Run an existing `anyrender` 0.16 painter against Imaging. The result is a
validated, owned [`imaging::record::Scene`] for replay, analysis or capture.

## Migrating a painter

Keep functions that draw into `&mut impl PaintScene`. Pass them a
[`SceneBuilder`] and check [`SceneBuilder::finish`] before using the result.

```rust
use anyrender_imaging::{SceneBuilder, anyrender::{AntiAliasing, PaintScene}};
use imaging::{kurbo::{Affine, Rect}, peniko::{Color, Fill}};

fn paint(target: &mut impl PaintScene) {
    target.fill(
        Fill::NonZero, Affine::IDENTITY, Color::BLACK, None,
        &Rect::new(4.0, 4.0, 28.0, 28.0), AntiAliasing::Enabled,
    );
}

let mut builder = SceneBuilder::new();
paint(&mut builder);
let scene = builder.finish()?;
assert_eq!(scene.draws().len(), 1);
# Ok::<(), anyrender_imaging::Error>(())
```

For an existing `anyrender::Scene`, call [`from_scene`]. To place several
recordings in one drawing, call `recording.replay(&mut builder, transform)`
for each one before finishing.

## Translation boundaries

- Shapes, gradients, raster images, scene patterns, positioned glyphs,
  clips and isolated layers retain their paint and transforms. General
  shapes use the default `AnyRender` path tolerance of 0.1.
- A mask covers earlier siblings in its enclosing layer. Luminance uses
  sRGB. Nested masks, patterns and filter images share a depth limit of 32.
- Box shadows use `AnyRender`'s spread geometry. Blurred shadows require
  foreground blur support from the selected renderer.
- Single-region foreground graphs support flood, blur and drop shadow
  with transparent edges, color matrix, offset, blend, composite,
  morphology, image and tile. Unsupported graphs and backdrop filters
  return an error. Renderer support for the resulting scene is separate.
- Renderer-owned resources, custom paints and even-odd glyph fills return
  errors. `AnyRender` itself replaces custom paints with transparent paint
  when recording them. Use the builder directly to detect those paints.
