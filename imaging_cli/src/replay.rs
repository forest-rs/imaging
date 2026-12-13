// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render a scene archive to PNG or SVG.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use imaging_scene_io::replay_dimensions;

use crate::{archive, render::Backend};

pub(super) const HELP: &str = "\
Usage: imaging replay [--backend skia|tiny-skia|vello-cpu|vello-gpu] <archive.imgscene> [<width> <height>] <output.png>

Render a scene archive to PNG. The default backend is Skia CPU.
Supply dimensions to override the recorded size or to replay a drawing-only archive.";

pub(super) const EXPORT_HELP: &str = "\
Usage: imaging export-svg <archive.imgscene> [<width> <height>] <output.svg>

Export a self-contained SVG with outlined glyphs and embedded PNG images.
Captured source text appears in plain text in the SVG's aria-label attributes.
Supply dimensions to override the viewport or to export a drawing-only archive.";

pub(super) fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    render(Args::parse(args, Format::Png(Backend::default()))?)
}

pub(super) fn export_svg(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    render(Args::parse(args, Format::Svg)?)
}

fn render(args: Args) -> Result<(), String> {
    if crate::same_path(&args.input, &args.output) {
        return Err("output must differ from the input archive".into());
    }
    let archive = archive::read(&args.input)?;
    let [width, height] = args
        .frame_size
        .or_else(|| archive.frame_size())
        .ok_or_else(|| "archive has no replay dimensions; provide <width> <height>".to_owned())?;
    let scene = archive::rebuild(&archive, &args.input)?;
    if let Format::Png(backend) = args.format {
        let (width, height) =
            replay_dimensions(width, height).map_err(|error| error.to_string())?;
        backend.render_png(&scene, width, height, &args.input, &args.output)
    } else {
        let svg = imaging_svg::to_svg(&scene, width, height)
            .map_err(|e| format!("failed to export {}: {e}", args.input.display()))?;
        std::fs::write(&args.output, svg)
            .map_err(|e| format!("failed to write {}: {e}", args.output.display()))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Format {
    Png(Backend),
    Svg,
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    input: PathBuf,
    frame_size: Option<[u32; 2]>,
    format: Format,
    output: PathBuf,
}

impl Args {
    fn parse(
        args: impl IntoIterator<Item = impl Into<OsString>>,
        format: Format,
    ) -> Result<Self, String> {
        let mut args = args.into_iter().map(Into::into).peekable();
        let help = match format {
            Format::Png(_) => HELP,
            Format::Svg => EXPORT_HELP,
        };
        let usage = || help.to_owned();
        let format = if args.peek().is_some_and(|arg| arg == "--backend") {
            if format == Format::Svg {
                return Err(usage());
            }
            args.next();
            Format::Png(Backend::parse(&args.next().ok_or_else(usage)?)?)
        } else {
            format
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
            format,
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

#[cfg(test)]
mod tests {
    use super::{Args, Backend, Format};
    use std::path::PathBuf;

    #[test]
    fn parses_expected_cli_shape() {
        let args = Args::parse(
            ["scene.imgscene", "640", "480", "out.png"],
            Format::Png(Backend::default()),
        )
        .unwrap();

        assert_eq!(
            args,
            Args {
                input: PathBuf::from("scene.imgscene"),
                frame_size: Some([640, 480]),
                format: Format::Png(Backend::Skia),
                output: PathBuf::from("out.png"),
            }
        );
    }

    #[test]
    fn rejects_wrong_argument_count() {
        let err =
            Args::parse(std::iter::empty::<&str>(), Format::Png(Backend::default())).unwrap_err();
        assert!(err.contains("Usage: imaging replay"));
    }
}
