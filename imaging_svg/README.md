# Imaging SVG

[![Crates.io](https://img.shields.io/crates/v/imaging_svg.svg)](https://crates.io/crates/imaging_svg)
[![Documentation](https://img.shields.io/docsrs/imaging_svg.svg)](https://docs.rs/imaging_svg)

<!-- cargo-rdme start -->

Export a recorded Imaging scene as a self-contained SVG document.

[`to_svg`] keeps paths, gradients, masks and supported filters as SVG primitives.
It outlines positioned glyphs and embeds raster images in PNG format. The output needs
no installed fonts. Glyph outlines are unhinted and text cannot be selected.
Unsupported operations return a contextual error before any output is published.

When a glyph run carries source text, its outline path includes the original
string in an `aria-label` attribute and the run direction in `direction`.
Omit sensitive text when recording. The exporter never guesses text from glyph IDs.

Strokes and stroke clips become filled outlines. Solid colors and gradient stops
use 8-bit sRGB channels. Viewers can differ in antialiasing, interpolation,
image sampling, mask color spaces and support for SVG 2 and CSS blend modes.
This exporter targets visual reuse. Keep the original scene to edit or replay it.

Backdrop filters, filter graphs, sweep gradients, reflected image sampling,
live external images, color glyphs and synthetic emboldening are unsupported.
Clamped image fills can require embedding extra edge pixels. Export rejects
padding that would add more than 16 MiB of uncompressed pixels to one image.

```rust
use imaging::{Painter, kurbo::Rect, peniko::Color, record::Scene};

let mut scene = Scene::new();
Painter::new(&mut scene).fill_rect(Rect::new(0., 0., 20., 10.), Color::BLACK);
let svg = imaging_svg::to_svg(&scene, 20, 10)?;
```

<!-- cargo-rdme end -->

[`to_svg`]: https://docs.rs/imaging_svg/latest/imaging_svg/fn.to_svg.html

## Export a capture

```sh
cargo run -p imaging_cli -- export-svg test_assets/archives/showcase.imgscene showcase.svg
```

For the reverse direction, use [svg_imaging](https://docs.rs/svg_imaging).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either [Apache License 2.0](https://github.com/forest-rs/imaging/blob/main/LICENSE-APACHE)
or [MIT](https://github.com/forest-rs/imaging/blob/main/LICENSE-MIT), at your option.
