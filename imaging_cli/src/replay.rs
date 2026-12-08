// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render a scene archive to PNG.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::PathBuf;

use image::ImageEncoder;
use image::codecs::png::PngEncoder;
use imaging::diagnostics::Diagnostic;
use imaging::{RgbaImage, record::Scene};
use imaging_scene_io::{SceneArchive, replay_dimensions};
use imaging_skia::SkiaCpuRenderer;
use imaging_vello_cpu::VelloCpuRenderer;

pub(super) const HELP: &str = "\
Usage: imaging replay [--backend skia|vello-cpu] <archive.imgscene> [<width> <height>] <output.png>

Render a scene archive to PNG. The default backend is Skia CPU.
Supply dimensions to override the recorded size or to replay a drawing-only archive.";

pub(super) fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), ReplayError> {
    let args = Args::parse(args).map_err(ReplayError::from)?;

    let input = File::open(&args.input).map_err(|err| {
        ReplayError::new(format!("failed to open {}: {err}", args.input.display()))
    })?;
    let archive = SceneArchive::read_from(BufReader::new(input)).map_err(|err| {
        ReplayError::new(format!(
            "failed to read archive {}: {err}",
            args.input.display()
        ))
    })?;
    let [width, height] = args
        .frame_size
        .or_else(|| archive.frame_size())
        .ok_or_else(|| {
            ReplayError::new("archive has no replay dimensions; provide <width> <height>".into())
        })?;
    let (width, height) =
        replay_dimensions(width, height).map_err(|error| ReplayError::new(error.to_string()))?;
    let scene = archive.to_scene().map_err(|err| {
        ReplayError::new(format!(
            "failed to rebuild scene from {}:\n{err}",
            args.input.display()
        ))
    })?;
    let diagnostics = scene.diagnose();
    if !diagnostics.is_empty() {
        eprintln!(
            "warning: {} diagnostic(s) while loading {}",
            diagnostics.len(),
            args.input.display()
        );
        for diagnostic in &diagnostics {
            print_diagnostic(diagnostic);
        }
    }

    let image = args.backend.render(&scene, width, height)?;

    let output = File::create(&args.output).map_err(|err| {
        ReplayError::new(format!("failed to create {}: {err}", args.output.display()))
    })?;
    write_png(output, &image).map_err(|err| {
        ReplayError::new(format!("failed to write {}: {err}", args.output.display()))
    })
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

#[derive(Debug)]
pub(super) struct ReplayError(String);

impl ReplayError {
    fn new(message: String) -> Self {
        Self(message)
    }
}

impl From<String> for ReplayError {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for ReplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReplayError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Backend {
    #[default]
    Skia,
    VelloCpu,
}

impl Backend {
    fn render(self, scene: &Scene, width: u16, height: u16) -> Result<RgbaImage, ReplayError> {
        match self {
            Self::Skia => SkiaCpuRenderer::new()
                .render_scene(scene, width, height)
                .map_err(|error| {
                    ReplayError::new(format!("Skia CPU failed to render scene: {error}"))
                }),
            Self::VelloCpu => VelloCpuRenderer::new(width, height)
                .render_scene_with_context(scene, width, height)
                .map_err(|error| {
                    ReplayError::new(format!("Vello CPU failed to render scene: {error}"))
                }),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    input: PathBuf,
    frame_size: Option<[u32; 2]>,
    backend: Backend,
    output: PathBuf,
}

impl Args {
    fn parse(args: impl IntoIterator<Item = impl Into<OsString>>) -> Result<Self, String> {
        let mut args = args.into_iter().map(Into::into).peekable();
        let usage = || HELP.to_owned();
        let backend = if args.peek().is_some_and(|arg| arg == "--backend") {
            args.next();
            match args.next().as_deref().and_then(OsStr::to_str) {
                Some("skia") => Backend::Skia,
                Some("vello-cpu") => Backend::VelloCpu,
                _ => return Err(usage()),
            }
        } else {
            Backend::default()
        };

        let input = args.next().ok_or_else(usage)?;
        let remainder: Vec<_> = args.collect();
        let (frame_size, output) = match remainder.as_slice() {
            [output] => (None, output),
            [width, height, output] => (
                Some([
                    parse_dimension("width", width)?,
                    parse_dimension("height", height)?,
                ]),
                output,
            ),
            _ => return Err(usage()),
        };
        Ok(Self {
            input: input.into(),
            frame_size,
            backend,
            output: output.into(),
        })
    }
}

fn parse_dimension(name: &str, value: &OsStr) -> Result<u32, String> {
    value
        .to_str()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|dimension| *dimension != 0)
        .ok_or_else(|| format!("{name} must be a positive pixel dimension"))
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
    use super::{Args, Backend};
    use std::path::PathBuf;

    #[test]
    fn parses_expected_cli_shape() {
        let args = Args::parse(["scene.imgscene", "640", "480", "out.png"]).unwrap();

        assert_eq!(
            args,
            Args {
                input: PathBuf::from("scene.imgscene"),
                frame_size: Some([640, 480]),
                backend: Backend::Skia,
                output: PathBuf::from("out.png"),
            }
        );
    }

    #[test]
    fn rejects_wrong_argument_count() {
        let err = Args::parse(std::iter::empty::<&str>()).unwrap_err();
        assert!(err.contains("Usage: imaging replay"));
    }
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
        let error = super::write_png(Unwritable, &frame).unwrap_err();
        let image::ImageError::IoError(error) = error else {
            panic!("expected a write error");
        };
        assert_eq!(error.to_string(), "output is unwritable");
    }
}
