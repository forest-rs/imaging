<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

The latest published `imaging_wgpu` release is [0.0.2](#002-2026-05-30), which was released on
2026-05-30. You can find its changes [documented below](#002-2026-05-30).

## [Unreleased]

### Added

- Added `request_headless_device` to request an adapter, device, and queue for offscreen rendering.
- Added `TextureImageRenderer` and `TextureImageError` for binding caller-owned textures
  to `imaging::ExternalImage` handles. Encoded scenes retain their bindings after unbinding.
  ([#74][] by [@waywardmonkeys][])

### Changed

- Texture image, target, renderer, and headless initialization errors are now non-exhaustive. Add a
  fallback arm to downstream matches.

- `TextureRenderer` implementations must now implement `create(adapter, device, queue)`.
  Delegate to the backend constructor and map initialization failures to `TextureRendererError`.
  Existing callers can continue to use the concrete constructors.
- Updated to `wgpu` 30.0.2 and removed the `wgpu-27`, `wgpu-28`, and `wgpu-29` features.
  Replace imports from `v27`, `v28`, or `v29` with the crate-root `wgpu`, `TextureRenderer`,
  and `TextureViewTarget` exports. Upgrade the device, queue, and targets to `wgpu` 30.

- `TextureRenderer::render_source_texture` now returns `wgpu::Texture` directly. Remove
  `type Texture` from trait implementations, replace `R::Texture` with `wgpu::Texture`,
  and simplify bounds such as `R: TextureRenderer<Texture = wgpu::Texture>` to `R: TextureRenderer`.

## [0.0.2][] (2026-05-30)

This release has an [MSRV][] of 1.92.

### Changed

- Bumped the default renderer lane to `wgpu` 29 while keeping `wgpu` 27 and 28 available through
  explicit version features and modules. ([#64][] by [@waywardmonkeys][])

## [0.0.1][] (2026-05-21)

This release has an [MSRV][] of 1.92.

This is the initial release.

[@waywardmonkeys]: https://github.com/waywardmonkeys

[#64]: https://github.com/forest-rs/imaging/pull/64

[#74]: https://github.com/forest-rs/imaging/pull/74

[Unreleased]: https://github.com/forest-rs/imaging/compare/imaging_wgpu-v0.0.2...HEAD
[0.0.2]: https://github.com/forest-rs/imaging/compare/imaging_wgpu-v0.0.1...imaging_wgpu-v0.0.2
[0.0.1]: https://github.com/forest-rs/imaging/releases/tag/imaging_wgpu-v0.0.1

[MSRV]: README.md#minimum-supported-rust-version-msrv
