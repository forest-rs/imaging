# imaging

Draw and render 2D graphics in Rust with Skia, Vello, or tiny-skia.

Use the same drawing API for shapes, text, images, and effects across CPU and GPU backends.
Render to an image or draw into an application-owned GPU texture.

Stream commands directly to a renderer with `Painter`, or record a `Scene` for replay and
testing. Add widget IDs or source locations so diagnostics can point back to the code that
produced a drawing. The core drawing API works with `no_std` and `alloc`.

## Get started

Render a scene to `out.png` with Vello CPU from a workspace checkout.

```sh
cargo run -p imaging_examples --example render_png_vello_cpu -- out.png
```

The `hello_scene` example builds and validates a recording. Open the API reference with
`cargo doc -p imaging --open`. [Learning path][learning path]

## Direction

We want a drawing’s meaning and source context to survive preparation, rendering, caching,
and export. Applications should be able to inspect how a backend will render a drawing,
understand approximations and fallback costs, reproduce failures from a capture, and see
which prepared work can be reused after an edit.

The drawing model should preserve information until a backend needs to lower it, while
letting backends choose different execution strategies. Streaming stays lightweight.
Recording, analysis, and preparation are optional layers. These benefits should matter with
a single renderer and provide shared foundations for new ones.

## Workspace

| Crate | Role |
| --- | --- |
| [`imaging`](imaging/) | `no_std` command vocabulary, authoring, recording, validation, and replay |
| [`imaging_examples`](imaging_examples/examples/) | Runnable examples for the command stream |
| [`imaging_vello_cpu`](imaging_vello_cpu/) | CPU rendering with Vello |
| [`imaging_tiny_skia`](imaging_tiny_skia/) | CPU rendering with tiny-skia |
| [`imaging_vello`](imaging_vello/) | GPU rendering with Vello Research and `wgpu` |
| [`imaging_vello_gpu`](imaging_vello_gpu/) | Vello GPU rendering through `wgpu` |
| [`imaging_skia`](imaging_skia/) | Skia integration |
| [`imaging_svg`](imaging_svg/) | SVG export for recorded scenes |
| [`imaging_wgpu`](imaging_wgpu/) | Shared renderer traits for application-owned `wgpu` textures |
| [`anyrender_imaging`](anyrender_imaging/) | Record AnyRender painting commands |
| [`svg_imaging`](svg_imaging/) | SVG adapter |
| [`velato_imaging`](velato_imaging/) | Velato/Lottie adapter |
| [`imaging_conformance`](imaging_conformance/) | Shared backend contract tests |
| [`imaging_snapshot_tests`](imaging_snapshot_tests/) | Visual cases and backend snapshot tests |
| [`imaging_wind_tunnel`](imaging_wind_tunnel/) | Benchmarks and measurements |

The core API is experimental and may change. Drawing feature support varies across backends.
GPU rendering requires a supported device.

## License

Licensed under either [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.

[learning path]: imaging/src/guide/learning_path.md
