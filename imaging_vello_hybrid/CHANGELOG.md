<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_vello_hybrid` are for [0.0.3](#003-2026-12-01).

## [Unreleased]

### Added

- Use `VelloHybridRenderer::encode_to_target` to preserve the target, clear rectangles,
  position the scene or supply depth. Existing texture-view calls still clear the full
  target and need no migration.
- Render sRGB and linear sRGB luminance masks on the GPU, including live textures.
  Existing mask commands need no migration.
- Render scene patterns using one Vello CPU tile of up to 4096 pixels per axis.
  Tile content must be renderable by Vello CPU, which excludes live GPU images.
- Bind `wgpu::ExternalTexture` input, including video frames, on devices with external-texture support.

### Changed

- Reuse texture IDs across scenes and avoid scanning previously drawn textures for each image.
- `VelloHybridRenderer::encode_scene` returns `SceneRenderError<Error>` with authored
  scopes, including those in masks. Match `failure.error` to handle a specific Vello
  Hybrid error.
- Updated the re-exported Vello GPU to 0.5, along with Vello Common 0.5 and Glifo 0.6.
  For native scenes, replace `reset_and_resize` with
  `reset_with(ResetOptions { size: Some((width, height)), shrink: false })`.
  Replace `reset_and_shrink` with `reset_with(ResetOptions { size: None, shrink: true })`.

## [0.0.3][] (2026-12-01)

This release has an [MSRV][] of 1.92.

### Added

- `VelloHybridRenderer::new_with_settings` accepts native Vello GPU render settings.
  Existing callers can continue using `new`. Use `default_memory_settings` as the starting
  point when adjusting Imaging's layer or glyph-atlas budget.
- Added alpha masks, ordered group filter chains, analytic blurred rounded rectangles, and
  synthetic glyph emboldening. Transformed replay preserves the filters' coordinate system.
  ([#75][], [#77][], and [#79][] by [@waywardmonkeys][])
- Gaussian blurs support different standard deviations along each destination axis.
  Drop shadows require an isotropic blur kernel.
- Bind caller-owned textures with `imaging_wgpu::TextureImageRenderer` and draw them as
  `imaging::ExternalImage` values. Encoded scenes retain their bindings and sample live
  texture contents. ([#74][] by [@waywardmonkeys][])
- Render into a caller-owned command encoder with `VelloHybridRenderer::encode_to_texture_view`.
  Submit it on the renderer's queue before rendering again or resetting the renderer.
  ([#80][] by [@waywardmonkeys][])
- `VelloHybridRenderer` implements `TextureRenderer::create(adapter, device, queue)` for GPU resources owned by the caller. The backend uses the supplied device and queue. ([#99][])

### Changed

- `Error` is now non-exhaustive. Add a fallback arm to downstream matches. Error messages describe
  the failure, and `Error::source` exposes wrapped causes. ([#113][] by [@waywardmonkeys][])

- Renamed `Error::InvalidScene` to `Error::InvalidSource`. Update pattern matches to the new name.
- Applications select graphics backends through their `wgpu` 30 dependency. Add `wgpu = "30.0.2"`
  to keep using the default backends.
- The native backend is now `vello_gpu` 0.4, with `vello_common` 0.4, Glifo 0.5, and
  `wgpu` 30.0.2. Upgrade dependencies that share their native types with this crate.
- Pass the full texture dimensions and a mip-level-zero view to
  `render_to_texture_view` and `encode_to_texture_view`. A size mismatch returns
  `Error::InvalidTargetDimensions`.
- Use `VelloHybridScene` in place of the native `vello_hybrid::Scene` to hold encoded draws.
  Use `VelloHybridSceneSink::with_renderer` to record draws that sample images, and call
  `finish()` to consume the sink and commit the recording. Render the resulting scene with
  the same renderer. Encoded scenes keep uploads alive through cache clearing and eviction.
  ([#74][] by [@waywardmonkeys][])
- Groups containing a filter graph return `Error::UnsupportedFilter`. ([#94][])

### Fixed

- Groups and filters can now use intermediate textures wider or taller than 4096 pixels when the GPU device supports them.
- Destructive blends on fills and strokes affect only their geometry.
  ([#73][] by [@waywardmonkeys][])
- Readback preserves row padding and unused trailing rows in oversized output buffers.

## [0.0.2][] (2026-05-30)

This release has an [MSRV][] of 1.92.

### Changed

- Updated the backend to `vello_hybrid` 0.0.9 and `wgpu` 29.
  ([#64][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys

[#64]: https://github.com/forest-rs/imaging/pull/64

[#73]: https://github.com/forest-rs/imaging/pull/73
[#74]: https://github.com/forest-rs/imaging/pull/74
[#75]: https://github.com/forest-rs/imaging/pull/75
[#77]: https://github.com/forest-rs/imaging/pull/77
[#79]: https://github.com/forest-rs/imaging/pull/79
[#80]: https://github.com/forest-rs/imaging/pull/80
[#94]: https://github.com/forest-rs/imaging/pull/94
[#99]: https://github.com/forest-rs/imaging/pull/99

[#113]: https://github.com/forest-rs/imaging/pull/113

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello_hybrid-v0.0.3...HEAD
[0.0.3]: https://github.com/forest-rs/imaging/compare/imaging_vello_hybrid-v0.0.2...imaging_vello_hybrid-v0.0.3
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_vello_hybrid-v0.0.1...imaging_vello_hybrid-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_vello_hybrid-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
