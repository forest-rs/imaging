# `anyrender_imaging`

[![Crates.io](https://img.shields.io/crates/v/anyrender_imaging.svg)](https://crates.io/crates/anyrender_imaging)
[![Documentation](https://img.shields.io/docsrs/anyrender_imaging.svg)](https://docs.rs/anyrender_imaging)

Run an existing `anyrender` 0.16 painter against Imaging. The result is a
validated, owned [`imaging::record::Scene`](https://docs.rs/imaging/latest/imaging/record/struct.Scene.html) for replay, analysis or capture.

## Migrating a painter

Keep functions that draw into `&mut impl PaintScene`. Pass them a
[`SceneBuilder`](https://docs.rs/anyrender_imaging/latest/anyrender_imaging/struct.SceneBuilder.html) and check [`SceneBuilder::finish`](https://docs.rs/anyrender_imaging/latest/anyrender_imaging/struct.SceneBuilder.html#method.finish) before using the result.

```rust
use anyrender_imaging::{SceneBuilder, anyrender::{AntiAliasing, PaintScene}};
use imaging::{kurbo::{Affine, Rect}, peniko::{Color, Fill}};

fn paint(target: &mut impl PaintScene) {
    target.fill(
        Fill::NonZero, Affine::IDENTITY, Color::BLACK, None,
        &Rect::new(4.0, 4.0, 28.0, 28.0), AntiAliasing::Enabled,
    );
}

fn main() -> Result<(), anyrender_imaging::Error> {
    let mut builder = SceneBuilder::new();
    paint(&mut builder);
    let scene = builder.finish()?;
    assert_eq!(scene.draws().len(), 1);
    Ok(())
}
```

For an existing `anyrender::Scene`, call [`from_scene`](https://docs.rs/anyrender_imaging/latest/anyrender_imaging/fn.from_scene.html). To place several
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
- Foreground and backdrop graphs cover all 16 `AnyRender` primitive families. When filters
  have different regions, inputs are cropped before the next effect samples them.
  Drop shadows require transparent edges and lighting requires unit kernel
  spacing. Turbulence seeds must fit in a signed 32-bit integer after truncation.
  Background and paint inputs return an error. Renderer support for the
  resulting scene is separate.
- Renderer-owned resources, custom paints and even-odd glyph fills return
  errors. `AnyRender` itself replaces custom paints with transparent paint
  when recording them. Use the builder directly to detect those paints.

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either [Apache License 2.0](https://github.com/forest-rs/imaging/blob/main/LICENSE-APACHE)
or [MIT](https://github.com/forest-rs/imaging/blob/main/LICENSE-MIT), at your option.
