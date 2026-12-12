# Backend map

The PNG example uses `imaging_vello_cpu` to render on the CPU. Run it from the workspace root.

```sh
cargo run -p imaging_examples --example render_png_vello_cpu -- out.png
```

| Crate | Role |
| --- | --- |
| `imaging_vello_cpu` | Vello CPU rendering to an image buffer, from a recorded scene or streamed commands |
| `imaging_tiny_skia` | tiny-skia CPU rendering to an image buffer, from a recorded scene or streamed commands |
| `imaging_vello` | Vello rendering through `wgpu`, to a texture or an image buffer via readback |
| `imaging_vello_hybrid` | Hybrid CPU/GPU Vello rendering through `wgpu`, to a texture or an image buffer via readback |
| `imaging_skia` | Skia canvas and CPU image rendering, with `gpu` support for compatible `wgpu` textures |
| `imaging_wgpu` | Shared texture renderer traits and target types for application-owned `wgpu` textures |

For GPU integrations, `imaging_wgpu` exposes `TextureRenderer` and `TextureViewTarget` for
rendering a drawing into an application-owned texture. Vello GPU and Vello Hybrid can also
sample application-owned textures bound to a [`crate::ExternalImage`]. A binding belongs to a
renderer. See the renderer's crate documentation for device, texture, and feature requirements.
To replay a drawing without its live textures, [capture their pixels](crate::guide::captures).

When drawing into an existing frame with Vello Hybrid, use
`VelloHybridRenderer::encode_to_target` and `vello_gpu::TargetInit::SrcOver`.
The host supplies the encoder and can position the scene within the target.
Rectangular clears only initialize pixels. They do not clip the drawing.

The `svg_imaging` and `velato_imaging` adapters lower input to `imaging` commands. The
`imaging_conformance` crate checks shared behavior, and `imaging_snapshot_tests` compares
rendered output against reference images.
