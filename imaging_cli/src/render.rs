// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render recorded drawings to PNG with the CLI's backends.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use image::ImageEncoder;
use image::codecs::png::PngEncoder;
use imaging::diagnostics::Diagnostic;
use imaging::{RgbaImage, record::Scene};
use imaging_skia::SkiaCpuRenderer;
use imaging_tiny_skia::TinySkiaRenderer;
use imaging_vello_cpu::VelloCpuRenderer;
use imaging_vello_gpu::VelloGpuRenderer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Backend {
    #[default]
    Skia,
    TinySkia,
    VelloCpu,
    VelloGpu,
}

impl Backend {
    pub(super) fn parse(name: &OsStr) -> Result<Self, String> {
        match name.to_str() {
            Some("skia") => Ok(Self::Skia),
            Some("tiny-skia") => Ok(Self::TinySkia),
            Some("vello-cpu") => Ok(Self::VelloCpu),
            Some("vello-gpu") => Ok(Self::VelloGpu),
            _ => Err(format!(
                "unknown backend {name:?}, expected skia, tiny-skia, vello-cpu or vello-gpu"
            )),
        }
    }

    pub(super) fn render_png(
        self,
        scene: &Scene,
        width: u32,
        height: u32,
        input: &Path,
        output: &Path,
    ) -> Result<(), String> {
        let diagnostics = scene.diagnose();
        if !diagnostics.is_empty() {
            eprintln!(
                "warning: {} diagnostic(s) while loading {}",
                diagnostics.len(),
                input.display()
            );
            for diagnostic in &diagnostics {
                print_diagnostic(diagnostic);
            }
        }

        let image = match self {
            Self::Skia => SkiaCpuRenderer::new()
                .render_scene(scene, width, height)
                .map_err(|error| format!("Skia CPU failed to render scene: {error}")),
            Self::TinySkia => TinySkiaRenderer::new()
                .render_scene(scene, width, height)
                .map_err(|error| format!("TinySkia failed to render scene: {error}")),
            Self::VelloCpu => VelloCpuRenderer::default()
                .render_scene(scene, width, height)
                .map_err(|error| format!("Vello CPU failed to render scene: {error}")),
            Self::VelloGpu => {
                let gpu = pollster::block_on(imaging_wgpu::request_headless_device())
                    .map_err(|err| format!("Vello GPU initialization failed: {err}"))?;
                let limit = gpu.device.limits().max_texture_dimension_2d;
                if width.max(height) > limit {
                    return Err(format!(
                        "Vello GPU target {width}×{height} exceeds the device limit of {limit} pixels per side"
                    ));
                }
                // Encode the recording with its authored scopes before GPU execution.
                let mut renderer = VelloGpuRenderer::new(gpu.device, gpu.queue);
                let native = renderer
                    .encode_scene(scene, width, height)
                    .map_err(|err| format!("Vello GPU failed to render scene: {err}"))?;
                renderer
                    .render(&native, width, height)
                    .map_err(|err| format!("Vello GPU failed to render scene: {err}"))
            }
        }?;

        let file = File::create(output)
            .map_err(|error| format!("failed to create {}: {error}", output.display()))?;
        write_png(file, &image)
            .map_err(|error| format!("failed to write {}: {error}", output.display()))
    }
}

fn write_png<W: Write>(output: W, image: &RgbaImage) -> image::ImageResult<()> {
    let mut output = PngOutput {
        writer: BufWriter::new(output),
        error: None,
    };
    let encoded = PngEncoder::new(&mut output).write_image(
        &image.data,
        image.width,
        image.height,
        image::ExtendedColorType::Rgba8,
    );
    if let Some(error) = output.error.take() {
        return Err(error.into());
    }
    encoded?;
    let flushed = output.flush();
    if let Some(error) = output.error {
        return Err(error.into());
    }
    flushed?;
    Ok(())
}

// The PNG encoder can issue its final write during drop. Remember any error it cannot
// return, then explicitly flush the outer buffer before reporting success.
struct PngOutput<W: Write> {
    writer: BufWriter<W>,
    error: Option<io::Error>,
}

impl<W: Write> PngOutput<W> {
    fn record_error<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        match result {
            Err(error) if error.kind() != io::ErrorKind::Interrupted => {
                let kind = error.kind();
                self.error.get_or_insert(error);
                Err(kind.into())
            }
            result => result,
        }
    }
}

impl<W: Write> Write for PngOutput<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let result = self.writer.write(bytes);
        self.record_error(result)
    }

    fn flush(&mut self) -> io::Result<()> {
        let result = self.writer.flush();
        self.record_error(result)
    }
}

fn print_diagnostic(diagnostic: &Diagnostic) {
    eprintln!(
        "  command {}: {:?}",
        diagnostic.command_index, diagnostic.kind
    );
    for context in &diagnostic.contexts {
        match &context.source {
            Some(source) => eprintln!(
                "    {context} @ {}:{}:{}",
                source.file, source.line, source.column,
            ),
            None => eprintln!("    {context}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::write_png;

    #[test]
    fn reports_a_buffered_png_write_failure() {
        use std::io::{self, Write};

        struct Unwritable;
        impl Write for Unwritable {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "output is unwritable",
                ))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let frame = imaging::RgbaImage::new(1, 1);
        let error = write_png(Unwritable, &frame).unwrap_err();
        let image::ImageError::IoError(error) = error else {
            panic!("expected a write error");
        };
        assert_eq!(error.to_string(), "output is unwritable");
    }
}
