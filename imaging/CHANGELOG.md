<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `imaging` release is [0.0.1](#001-2026-05-21), which was released on
2026-05-21. You can find its changes [documented below](#001-2026-05-21).

## [Unreleased]

### Added

- Diagnostics report zero-area filled rectangles, zero-opacity unfiltered source-over groups,
  and empty glyph runs. Use `Diagnostic::summary` or `DiagnosticKind::summary` to display a
  short message.

- Isolated groups can retain a filter graph with `GroupRef::with_filter_graph`. Filter graphs
  describe filter regions, primitive inputs, color interpolation, and a selected output.

### Changed

- The validation, filter graph, and renderer error enums are now non-exhaustive. Add a fallback
  arm to downstream matches on these enums.

- `Composite::new` preserves its alpha argument. Validation reports `InvalidAlpha` for values
  outside `0..=1` and for NaN. Callers that rely on saturation can pass `alpha.clamp(0.0, 1.0)`.

- Renamed `RenderContentError::InvalidScene` to `RenderContentError::InvalidSource`. Update pattern matches to the new name.

- Renderer implementations should call `RenderSource::paint_after_validation` after
  `RenderSource::validate` succeeds. Closure and custom sources now receive the shared
  validation checks while drawing. A recorded scene is checked once before drawing.

- `Scene::validate` and `ValidatingSink::finish` now return the same `validation::ValidationError`.
  Match on `error.kind` using `ValidationErrorKind` and read the active context from `error.contexts`.
  The existing `record::ValidateError` name also refers to this type.
  Retained scenes now check draw payloads and applied masks with the streaming rules.
  An undefined group mask ID returns `UndefinedMask`.

- For struct literals and direct assignment, wrap `GroupRef::filters` in
  `FilterEffectsRef::Chain` and `record::Group::filters` in `FilterEffects::Chain`.
  `GroupRef::with_filters` accepts a simple filter slice.

- `DiagnosticKind` is now non-exhaustive. Add a wildcard arm such as
  `_ => report(diagnostic.summary())` to handle new diagnostic kinds in downstream matches.

- `TransparentDraw` now requires normal source-over blending. For glyph runs, it checks
  composite opacity, since color glyphs can paint with a transparent foreground brush.

### Fixed

- Diagnostics for empty clips, empty groups, and identity groups report the context active at
  the opening command when context and drawing scopes cross.
- Clips attached to groups report the same geometry diagnostics as standalone clips.

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging-v0.0.1...HEAD
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
