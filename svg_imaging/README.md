<div align="center">

# SVG Imaging

**SVG parsing and rendering through imaging.**

[![Latest published version.](https://img.shields.io/crates/v/svg_imaging.svg)](https://crates.io/crates/svg_imaging)
[![Documentation build status.](https://img.shields.io/docsrs/svg_imaging.svg)](https://docs.rs/svg_imaging)
[![Apache 2.0 or MIT license.](https://img.shields.io/badge/license-Apache--2.0_OR_MIT-blue.svg)](#license)
\
[![GitHub Actions CI status.](https://img.shields.io/github/actions/workflow/status/forest-rs/imaging/ci.yml?logo=github&label=CI)](https://github.com/forest-rs/imaging/actions)

</div>

<!-- We use cargo-rdme to update the README with the contents of lib.rs.
To edit the following section, update it in lib.rs, then run:
cargo rdme --workspace-project=svg_imaging --heading-base-level=0
Full documentation at https://github.com/orium/cargo-rdme -->

<!-- Intra-doc links used in lib.rs may be evaluated here. -->

<!-- cargo-rdme start -->

`svg_imaging`: parse SVG with `usvg` and render it through `imaging`.

The crate intentionally sits between SVG parsing and backend rendering:
- [`usvg`] parses and normalizes SVG input.
- `svg_imaging` lowers supported SVG semantics into a crate-local render plan.
- [`imaging`] executes that plan through [`imaging::Painter`].

This crate is explicit about gaps. Unsupported features are reported in [`RenderReport`]
instead of being silently discarded.

Current support includes path fills and strokes, gradients, paint order, isolated group
compositing, clip paths including unions of independently filled children and referenced
clip-path chains, nested and referenced masks lowered through reusable `imaging` mask
definitions, text lowered through `usvg`'s flattened vector output, nested SVG
`<image>` nodes, and raster PNG/JPEG/GIF/WebP `<image>` nodes. Repeating patterns retain their
scene, tile placement and paint opacity for fills and strokes. SVG `crispEdges` and `optimizeSpeed` request binary path coverage.
Linear-light gradients and luminance masks depend on the Imaging backend.

Filter lowering preserves the normalized SVG primitives, resolved inputs, color spaces, and
regions from `usvg`, including retained `feImage` content. Ordered chains of `feFlood`,
`feOffset`, and sRGB `feGaussianBlur` and `feDropShadow` can use Imaging's linear filter API
when each input is the preceding result or the source at the start of a filter. Other chains
use Imaging's filter graph API. If a chain cannot be lowered, the report identifies the
affected group, which is drawn with its original content. Filter execution depends on the
Imaging backend.

[`ParseOptions::default()`] resolves no fonts. To render text, provide a font resolver
in [`ParseOptions::resolvers`]. [`usvg::FontdbResolver`] can load a font database once
and be reused for multiple documents.

```rust
use svg_imaging::{ParseOptions, usvg};

let fonts = usvg::FontdbResolver::new(move || {
    let mut database = usvg::fontdb::Database::new();
    database.load_font_data(font_bytes);
    database
});
let mut options = ParseOptions::default();
options.resolvers.font = &fonts;
svg_imaging::SvgDocument::from_str(svg, &options)
```

`svg_imaging` requires the Rust standard library. SVG parsing through `usvg` and raster
image decoding through `image` both require `std`.

```rust
use imaging::{Painter, record::Scene};
use svg_imaging::{ParseOptions, RenderOptions, SvgDocument};

let svg = br#"
    <svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>
        <rect x='1' y='1' width='14' height='14' fill='#3465a4'/>
    </svg>
"#;

let document = SvgDocument::from_data(svg, &ParseOptions::default())?;
let mut scene = Scene::new();
let mut painter = Painter::new(&mut scene);
let report = document.render(&mut painter, &RenderOptions::default())?;

assert!(report.unsupported_features.is_empty());
assert!(!scene.commands().is_empty());
```

<!-- cargo-rdme end -->

[`imaging`]: https://docs.rs/imaging/latest/imaging/
[`imaging::Painter`]: https://docs.rs/imaging/latest/imaging/struct.Painter.html
[`ParseOptions::default()`]: https://docs.rs/svg_imaging/latest/svg_imaging/struct.ParseOptions.html#method.default
[`ParseOptions::resolvers`]: https://docs.rs/svg_imaging/latest/svg_imaging/struct.ParseOptions.html#structfield.resolvers
[`RenderReport`]: https://docs.rs/svg_imaging/latest/svg_imaging/struct.RenderReport.html
[`usvg`]: https://docs.rs/usvg/latest/usvg/
[`usvg::FontdbResolver`]: https://docs.rs/usvg/latest/usvg/struct.FontdbResolver.html

## Minimum supported Rust Version (MSRV)

This crate has been verified to compile with **Rust 1.92** and later.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE] or <http://www.apache.org/licenses/LICENSE-2.0>), or
- MIT license ([LICENSE-MIT] or <http://opensource.org/licenses/MIT>),

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

## Contribution

Contributions are welcome by pull request. The [Rust code of conduct] applies.
Please feel free to add your name to the [AUTHORS] file in any substantive pull request.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

[LICENSE-APACHE]: https://github.com/forest-rs/imaging/blob/main/LICENSE-APACHE
[LICENSE-MIT]: https://github.com/forest-rs/imaging/blob/main/LICENSE-MIT
[Rust code of conduct]: https://www.rust-lang.org/policies/code-of-conduct
[AUTHORS]: https://github.com/forest-rs/imaging/blob/main/AUTHORS
