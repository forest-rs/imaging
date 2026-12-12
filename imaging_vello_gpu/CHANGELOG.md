<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

## [Unreleased]

This is the first release under the `imaging_vello_gpu` name. To migrate from
`imaging_vello_hybrid`, change the Cargo dependency and imports, then replace the
`VelloHybrid` prefix with `VelloGpu` on the renderer, scene and scene sink.

### Added

- Use `VelloGpuRenderer::encode_to_target` to preserve the target, clear rectangles,
  position the scene or supply depth. Existing texture-view calls still clear the full
  target and need no migration.
- Render sRGB and linear sRGB luminance masks on the GPU, including live textures.
  Existing mask commands need no migration.
- Render scene patterns using one Vello CPU tile of up to 4096 pixels per axis.
  Tile content must be renderable by Vello CPU, which excludes live GPU images.
- Bind `wgpu::ExternalTexture` input, including video frames, on devices with external-texture support.

### Changed

- Reuse texture IDs across scenes and avoid scanning previously drawn textures for each image.
- `VelloGpuRenderer::encode_scene` returns `SceneRenderError<Error>` with authored
  scopes, including those in masks. Match `failure.error` to handle a specific Vello GPU error.
- Updated the re-exported Vello GPU to 0.5, along with Vello Common 0.5 and Glifo 0.6.
  For native scenes, replace `reset_and_resize` with
  `reset_with(ResetOptions { size: Some((width, height)), shrink: false })`.
  Replace `reset_and_shrink` with `reset_with(ResetOptions { size: None, shrink: true })`.

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_vello_hybrid-v0.0.3...HEAD
