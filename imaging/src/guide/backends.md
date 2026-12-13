# Backend map

The PNG example uses `imaging_vello_cpu` to render on the CPU. Run it from the workspace root.

```sh
cargo run -p imaging_examples --example render_png_vello_cpu -- out.png
```

| Crate | Role |
| --- | --- |
| `imaging_vello_cpu` | Vello CPU rendering to an image buffer, from a recorded scene or streamed commands |
| `imaging_tiny_skia` | tiny-skia CPU rendering to an image buffer, from a recorded scene or streamed commands |
| `imaging_vello` | Vello Research rendering through `wgpu`, to a texture or an image buffer via readback |
| `imaging_vello_gpu` | Vello GPU rendering through `wgpu`, to a texture or an image buffer via readback |
| `imaging_skia` | Skia canvas and CPU image rendering, with `gpu` support for compatible `wgpu` textures |
| `imaging_svg` | Self-contained SVG export with embedded images and outlined glyphs |
| `imaging_wgpu` | Shared texture renderer traits and target types for application-owned `wgpu` textures |

For GPU integrations, `imaging_wgpu` exposes `TextureRenderer` and `TextureViewTarget` for
rendering a drawing into an application-owned texture. Vello Research and Vello GPU can also
sample application-owned textures bound to a [`crate::ExternalImage`]. A binding belongs to a
renderer. See the renderer's crate documentation for device, texture, and feature requirements.
To replay a drawing without its live textures, [capture their pixels](crate::guide::captures).

When drawing into an existing frame with Vello GPU, use
`VelloGpuRenderer::encode_to_target` and `vello_gpu::TargetInit::SrcOver`.
The host supplies the encoder and can position the scene within the target.
Rectangular clears only initialize pixels. They do not clip the drawing.

For SVG input, use `svg_imaging`. For Lottie animations, use `velato_imaging`.
To record an existing AnyRender painter, pass it an `anyrender_imaging::SceneBuilder`
and call `finish` to check the translation. These adapters can produce scenes that
request effects a particular backend cannot render. Skia and tiny-skia with `std`
support foreground and backdrop graphs. SVG export rejects graphs and backdrops.

The
`imaging_conformance` crate checks shared behavior, and `imaging_snapshot_tests` compares
rendered output against reference images.
