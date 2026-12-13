// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The Imaging command-line tool.

use std::ffi::OsString;
use std::fmt::Display;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod archive;
mod render;
mod replay;
mod svg;

const HELP: &str = "\
Usage: imaging <command>

Commands:
  inspect     List what a scene archive contains
  validate    Check archive integrity and drawing semantics
  replay      Render a scene archive to PNG
  export-svg  Export a scene archive as a self-contained SVG
  render-svg  Render an SVG to PNG and optionally capture it

Use imaging <command> --help for command options.";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let command = args.next().unwrap_or_else(|| OsString::from("--help"));
    match command.to_str() {
        Some("--help" | "-h") => println!("{HELP}"),
        Some("--version" | "-V") => println!("imaging {}", env!("CARGO_PKG_VERSION")),
        Some("inspect") => return dispatch(args, archive::INSPECT_HELP, archive::inspect),
        Some("validate") => return dispatch(args, archive::VALIDATE_HELP, archive::validate),
        Some("replay") => return dispatch(args, replay::HELP, replay::run),
        Some("export-svg") => return dispatch(args, replay::EXPORT_HELP, replay::export_svg),
        Some("render-svg") => return dispatch(args, svg::HELP, svg::run),
        _ => {
            eprintln!("unknown command {command:?}\n\n{HELP}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

fn dispatch<I, E>(
    mut args: Peekable<I>,
    help: &str,
    run: impl FnOnce(Peekable<I>) -> Result<(), E>,
) -> ExitCode
where
    I: Iterator<Item = OsString>,
    E: Display,
{
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{help}");
    } else if let Err(error) = run(args) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn same_path(a: &Path, b: &Path) -> bool {
    fn resolved(path: &Path) -> Option<PathBuf> {
        path.canonicalize().ok().or_else(|| {
            Some(
                std::path::absolute(path)
                    .ok()?
                    .parent()?
                    .canonicalize()
                    .ok()?
                    .join(path.file_name()?),
            )
        })
    }
    a == b || matches!((resolved(a), resolved(b)), (Some(a), Some(b)) if a == b)
}
