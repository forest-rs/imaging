<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_vello` are for [0.0.4](#004-2026-12-14).

## [Unreleased]

### Fixed

- Apply glyph transforms in y-down glyph-local space, as the other backends do.
  A positive horizontal skew previously leaned glyphs the opposite way.
  ([#194][] by [@waywardmonkeys][])

## [0.0.4][] (2026-12-14)

This release has an [MSRV][] of 1.92.

### Added

- Render scene patterns using one Vello CPU tile of up to 4096 pixels per axis.
  Tile content must be renderable by Vello CPU, which excludes live GPU images.
  ([#159][] by [@waywardmonkeys][])

### Changed

- Pass `u32` dimensions directly to `render` and `render_into`, as for `encode_scene`.
  Invalid offscreen texture sizes return `Error::Target` before allocation.
  ([#172][] by [@waywardmonkeys][])
- `VelloRenderer::encode_scene` returns `SceneRenderError<Error>` with authored scopes,
  including those in masks. Match `failure.error` to handle a specific Vello error.
  ([#135][] by [@waywardmonkeys][])
- Updated the re-exported Vello to 0.12.1. Update Vello Encoding and Vello Shaders
  together to 0.12.1 when using them directly, and use Skrifa 0.50 for shared font types.
  ([#126][] by [@waywardmonkeys][])

## [0.0.3][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- Added alpha masks and synthetic glyph emboldening.
  ([#75][] and [#79][] by [@waywardmonkeys][])
- Bind caller-owned textures with `imaging_wgpu::TextureImageRenderer` and draw them as
  `imaging::ExternalImage` values. Encoded scenes retain their bindings and sample live
  texture contents. ([#74][] by [@waywardmonkeys][])
- `VelloRenderer` implements `TextureRenderer::create(adapter, device, queue)` for GPU resources owned by the caller. The backend uses the supplied device and queue. ([#99][])

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes. ([#113][] by [@waywardmonkeys][])

- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.
- Applications select graphics backends through their `wgpu` 30 dependency. Add `wgpu = "30.0.2"`
  to keep using the default backends.
- Updated to Vello 0.12 and `wgpu` 30.0.2. Remove the `vello-0-7`, `vello-0-8`, and
  `vello-0-9` features and upgrade caller-owned GPU handles to `wgpu` 30.
- Use `VelloScene` for encoding, recording, and rendering. Wrap native `vello::Scene`
  commands with `VelloScene::from`, or use `VelloSceneSink::with_renderer` to record
  with external images. Call `finish()` to consume the sink and commit the recording.
  Render scenes that reference external images with the renderer that encoded them.
  ([#74][] by [@waywardmonkeys][])
- Groups containing a filter graph return `Error::UnsupportedFilter`. ([#94][])

### Fixed

- Glyph compositing applies opacity once. ([#73][] by [@waywardmonkeys][])

## [0.0.2][] (2026-05-30)

This release has an [MSRV][] of 1.92.

### Changed

- Updated the backend to Vello 0.9 and `wgpu` 29. ([#64][] by [@waywardmonkeys][])
- Kept the `vello-0-7` and `vello-0-8` compatibility features for integrations that still use
  `wgpu` 27 or 28. ([#64][] by [@waywardmonkeys][])
- Enabled glyph brush transforms through the Vello 0.9 glyph-run API.
  ([#64][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys

[#64]: https://github.com/forest-rs/imaging/pull/64

[#73]: https://github.com/forest-rs/imaging/pull/73
[#74]: https://github.com/forest-rs/imaging/pull/74
[#75]: https://github.com/forest-rs/imaging/pull/75
[#79]: https://github.com/forest-rs/imaging/pull/79
[#94]: https://github.com/forest-rs/imaging/pull/94
[#99]: https://github.com/forest-rs/imaging/pull/99

[#113]: https://github.com/forest-rs/imaging/pull/113

[#126]: https://github.com/forest-rs/imaging/pull/126
[#135]: https://github.com/forest-rs/imaging/pull/135
[#159]: https://github.com/forest-rs/imaging/pull/159
[#172]: https://github.com/forest-rs/imaging/pull/172
[#194]: https://github.com/forest-rs/imaging/pull/194

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello-v0.0.4...HEAD
[0.0.4]: https://github.com/forest-rs/imaging/compare/imaging_vello-v0.0.3...imaging_vello-v0.0.4
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging_vello-v0.0.2...imaging_vello-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_vello-v0.0.1...imaging_vello-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_vello-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
