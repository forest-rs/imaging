# Capture and replay a drawing

A `.imgscene` capture packages a recorded drawing, its frame size, and the resources needed
to render it again. Use one to reproduce a rendering problem in a workspace checkout without
running the application that produced the drawing.

## Save a capture

In an application that uses `imaging` and `imaging_scene_io`, paint into an owned
[`crate::record::Scene`]. Pass the original frame dimensions in pixels to
`SceneArchive::capture`. Use [`crate::with_context!`] to attach a label and the source location
to commands from a widget or drawing routine.

```rust,ignore
use imaging::{Painter, kurbo::Rect, peniko::Color, record::Scene};
use imaging_scene_io::{SceneArchive, SceneArchiveError};
use std::fs::File;

fn main() -> Result<(), SceneArchiveError> {
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    imaging::with_context!(painter, "toolbar/button", |painter| {
        painter.fill_rect(Rect::new(16.0, 16.0, 112.0, 48.0), Color::WHITE);
    });

    SceneArchive::capture(&scene, 320, 180)?
        .write_to(File::create("frame.imgscene")?)?;
    Ok(())
}
```

Capture validates the drawing and includes its authored context, original font bytes and
collection face indices, and raster images. Check those resources and any source paths
before sharing an archive.

## Inspect, validate, and replay

Run these commands from a workspace checkout. The Overstory fixture contains a dashboard
drawing and a frozen viewport.

```sh
cargo run -p imaging_cli -- inspect test_assets/archives/overstory-dashboard.imgscene
cargo run -p imaging_cli -- validate test_assets/archives/overstory-dashboard.imgscene
cargo run -p imaging_cli -- replay test_assets/archives/overstory-dashboard.imgscene out.png
```

- `inspect` reads the archive and reports its frame size, counts of stored commands and
  resources, and authored context. It can inspect a readable archive even when its drawing is
  invalid.
- `validate` checks archive integrity and reconstructs and validates the drawing without
  running a renderer. Advisory diagnostics do not fail this check.
- `replay` renders to PNG with Skia CPU by default. It prints advisory diagnostics and reports
  backend failures. Select `--backend tiny-skia`, `--backend vello-cpu` or
  `--backend vello-hybrid` to reproduce a particular renderer's behavior. Hybrid requires
  a wgpu device. Both Vello paths include authored context when rejecting a command.

To reproduce a backend-specific problem, share the capture and name the backend used for the
failing frame. Captures written with `SceneArchive::from_scene` have no frame size. Supply the
width and height between the archive and output paths to replay one.

## Freeze a live image

An [`crate::ExternalImage`] in a recorded scene identifies a live image supplied by the
application. To capture a video frame or a texture-backed viewport, use
`SceneArchive::capture_with_images` and return the pixels for each handle as
[`crate::peniko::ImageData`]. The snapshot must match the handle's dimensions and alpha encoding.
Capture calls the callback once per referenced handle, including handles used inside patterns,
masks and filter graphs. On replay the snapshot is an ordinary raster image, so the application does not
need to recreate the live texture binding.
