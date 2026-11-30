<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

## Unreleased

This is the first crates.io release of the tiny-skia CPU backend.

- Render recorded scenes and streaming commands into RGBA8 buffers with `TinySkiaRenderer`.
  The default configuration uses `std`. For alloc-only targets, disable default features and
  enable `libm`.
- Supports alpha and luminance masks, ordered group filter chains, and synthetic glyph
  emboldening. Group filter graphs return `Error::UnsupportedFilter`. ([#94][])
- For users of the Git version, update pattern matches from `Error::InvalidScene` to
  `Error::InvalidSource`.

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes.

### Fixed

- Empty clip paths and zero-area clip intersections suppress drawing until popped. Isolated groups
  preserve inherited clips when popping their own clips.

[#94]: https://github.com/forest-rs/imaging/pull/94

[MSRV]: README.md#minimum-supported-rust-version-msrv
