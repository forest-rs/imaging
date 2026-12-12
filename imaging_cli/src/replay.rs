// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render a scene archive to PNG.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use imaging_scene_io::replay_dimensions;

use crate::{archive, render::Backend};

pub(super) const HELP: &str = "\
Usage: imaging replay [--backend skia|tiny-skia|vello-cpu|vello-hybrid] <archive.imgscene> [<width> <height>] <output.png>

Render a scene archive to PNG. The default backend is Skia CPU.
Supply dimensions to override the recorded size or to replay a drawing-only archive.";

pub(super) fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let args = Args::parse(args)?;
    let archive = archive::read(&args.input)?;
    let [width, height] = args
        .frame_size
        .or_else(|| archive.frame_size())
        .ok_or_else(|| "archive has no replay dimensions; provide <width> <height>".to_owned())?;
    let (width, height) = replay_dimensions(width, height).map_err(|error| error.to_string())?;
    let scene = archive::rebuild(&archive, &args.input)?;
    args.backend
        .render_png(&scene, width, height, &args.input, &args.output)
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
            Backend::parse(&args.next().ok_or_else(usage)?)?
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
}
