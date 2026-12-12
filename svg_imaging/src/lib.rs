// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! `svg_imaging`: parse SVG with `usvg` and render it through `imaging`.
//!
//! The crate intentionally sits between SVG parsing and backend rendering:
//! - [`usvg`] parses and normalizes SVG input.
//! - `svg_imaging` lowers supported SVG semantics into a crate-local render plan.
//! - [`imaging`] executes that plan through [`imaging::Painter`].
//!
//! This crate is explicit about gaps. Unsupported features are reported in [`RenderReport`]
//! instead of being silently discarded.
//!
//! Current support includes path fills and strokes, gradients, paint order, isolated group
//! compositing, clip paths including unions of independently filled children and referenced
//! clip-path chains, nested and referenced masks lowered through reusable `imaging` mask
//! definitions, text lowered through `usvg`'s flattened vector output, nested SVG
//! `<image>` nodes, and raster PNG/JPEG/GIF/WebP `<image>` nodes. Repeating patterns retain their
//! scene, tile placement and paint opacity for fills and strokes. SVG `crispEdges` and `optimizeSpeed` request binary path coverage.
//! Linear-light gradients and luminance masks depend on the Imaging backend.
//!
//! Filter lowering preserves the normalized SVG primitives, resolved inputs, color spaces, and
//! regions from `usvg`, including retained `feImage` content. Ordered chains of `feFlood`,
//! `feOffset`, and sRGB `feGaussianBlur` and `feDropShadow` can use Imaging's linear filter API
//! when each input is the preceding result or the source at the start of a filter. Other chains
//! use Imaging's filter graph API. If a chain cannot be lowered, the report identifies the
//! affected group, which is drawn with its original content. Filter execution depends on the
//! Imaging backend.
//!
//! [`ParseOptions::default()`] resolves no fonts. To render text, provide a font resolver
//! in [`ParseOptions::resolvers`]. [`usvg::FontdbResolver`] can load a font database once
//! and be reused for multiple documents.
//!
//! ```rust
//! use svg_imaging::{ParseOptions, usvg};
//!
//! # fn parse(svg: &str, font_bytes: Vec<u8>) -> Result<svg_imaging::SvgDocument, svg_imaging::Error> {
//! let fonts = usvg::FontdbResolver::new(move || {
//!     let mut database = usvg::fontdb::Database::new();
//!     database.load_font_data(font_bytes);
//!     database
//! });
//! let mut options = ParseOptions::default();
//! options.resolvers.font = &fonts;
//! svg_imaging::SvgDocument::from_str(svg, &options)
//! # }
//! ```
//!
//! `svg_imaging` requires the Rust standard library. SVG parsing through `usvg` and raster
//! image decoding through `image` both require `std`.
//!
//! ```rust
//! use imaging::{Painter, record::Scene};
//! use svg_imaging::{ParseOptions, RenderOptions, SvgDocument};
//!
//! let svg = br#"
//!     <svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>
//!         <rect x='1' y='1' width='14' height='14' fill='#3465a4'/>
//!     </svg>
//! "#;
//!
//! let document = SvgDocument::from_data(svg, &ParseOptions::default())?;
//! let mut scene = Scene::new();
//! let mut painter = Painter::new(&mut scene);
//! let report = document.render(&mut painter, &RenderOptions::default())?;
//!
//! assert!(report.unsupported_features.is_empty());
//! assert!(!scene.commands().is_empty());
//! # Ok::<(), svg_imaging::Error>(())
//! ```

mod diagnostics;
mod document;
mod emit;
mod lower;
mod plan;

pub use diagnostics::{RenderReport, UnsupportedFeature, UnsupportedFeatureKind};
pub use document::{ParseOptions, RenderOptions, SvgDocument};
pub use usvg;

/// Error produced while parsing or rendering SVG content.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The source SVG could not be parsed by `usvg`.
    Parse(usvg::Error),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Parse(err) => write!(f, "failed to parse SVG: {err}"),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Parse(error) => Some(error),
        }
    }
}

impl From<usvg::Error> for Error {
    fn from(value: usvg::Error) -> Self {
        Self::Parse(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_error_exposes_usvg_cause() {
        let error = SvgDocument::from_data(b"not SVG", &ParseOptions::default()).unwrap_err();
        let source = core::error::Error::source(&error).unwrap();

        assert!(source.is::<usvg::Error>());
        assert_eq!(error.to_string(), format!("failed to parse SVG: {source}"));
    }
}
