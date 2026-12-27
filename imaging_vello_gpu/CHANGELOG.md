<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest release notes for `imaging_vello_gpu` are for [0.0.4](#004-2026-12-14).

## [Unreleased]

### Fixed

- Render color bitmap glyphs, such as `sbix` and `CBDT` emoji, instead of panicking during
  rendering. Sinks created with `VelloGpuSceneSink::new` cannot upload them and return the new
  `Error::UnsupportedBitmapGlyph`; use `VelloGpuSceneSink::with_renderer` instead.
  ([#195][] by [@waywardmonkeys][])

## [0.0.4][] (2026-12-14)

This release has an [MSRV][] of 1.92.

This is the first release under the `imaging_vello_gpu` name. To migrate from
`imaging_vello_hybrid`, change the Cargo dependency and imports, then replace the
`VelloHybrid` prefix with `VelloGpu` on the renderer, scene and scene sink.
([#170][] by [@waywardmonkeys][])

### Added

- Render sequential foreground filter graphs with native layers and per-step clips.
  ([#187][] by [@waywardmonkeys][])
- Use `VelloGpuRenderer::encode_to_target` to preserve the target, clear rectangles,
  position the scene or supply depth. Existing texture-view calls still clear the full
  target and need no migration.
  ([#168][] by [@waywardmonkeys][])
- Render sRGB and linear sRGB luminance masks on the GPU, including live textures.
  Existing mask commands need no migration.
  ([#166][] by [@waywardmonkeys][])
- Render scene patterns using one Vello CPU tile of up to 4096 pixels per axis.
  Tile content must be renderable by Vello CPU, which excludes live GPU images.
  ([#159][] by [@waywardmonkeys][])
- Bind `wgpu::ExternalTexture` input, including video frames, on devices with external-texture support.
  ([#134][] by [@waywardmonkeys][])

### Changed

- Pass `u32` dimensions to the renderer and scene. Scene dimensions are also
  returned as `u32`. Use `?` on `VelloGpuScene::new`, `new_with_level` and
  `reset_and_resize`. Sizes outside Vello's 16-bit range return `Error::Target`.
  A failed resize preserves the previous scene.
  ([#172][] by [@waywardmonkeys][])
- Reuse texture IDs across scenes and avoid scanning previously drawn textures for each image.
  ([#169][] by [@waywardmonkeys][])
- `VelloGpuRenderer::encode_scene` returns `SceneRenderError<Error>` with authored
  scopes, including those in masks. Match `failure.error` to handle a specific Vello GPU error.
  ([#135][] by [@waywardmonkeys][])
- Updated the re-exported Vello GPU to 0.5, along with Vello Common 0.5 and Glifo 0.6.
  For native scenes, replace `reset_and_resize` with
  `reset_with(ResetOptions { size: Some((width, height)), shrink: false })`.
  Replace `reset_and_shrink` with `reset_with(ResetOptions { size: None, shrink: true })`.
  ([#126][] by [@waywardmonkeys][])

[@waywardmonkeys]: https://github.com/waywardmonkeys
[#126]: https://github.com/forest-rs/imaging/pull/126
[#134]: https://github.com/forest-rs/imaging/pull/134
[#135]: https://github.com/forest-rs/imaging/pull/135
[#159]: https://github.com/forest-rs/imaging/pull/159
[#166]: https://github.com/forest-rs/imaging/pull/166
[#168]: https://github.com/forest-rs/imaging/pull/168
[#169]: https://github.com/forest-rs/imaging/pull/169
[#170]: https://github.com/forest-rs/imaging/pull/170
[#172]: https://github.com/forest-rs/imaging/pull/172
[#187]: https://github.com/forest-rs/imaging/pull/187
[#195]: https://github.com/forest-rs/imaging/pull/195

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello_gpu-v0.0.4...HEAD
[0.0.4]: https://github.com/forest-rs/imaging/releases/tag/imaging_vello_gpu-v0.0.4

[MSRV]: README.md#minimum-supported-rust-version-msrv
