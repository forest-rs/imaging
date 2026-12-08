// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Read, inspect, and validate archives independently of any renderer.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};

use imaging::record::Scene;
use imaging_scene_io::SceneArchive;

pub(super) const INSPECT_HELP: &str = "\
Usage: imaging inspect <archive.imgscene>

List the stored commands, resources, and authored context of an archive.
Counts include any subscenes. Use imaging validate to check the drawing.";

pub(super) const VALIDATE_HELP: &str = "\
Usage: imaging validate <archive.imgscene>

Check archive integrity and drawing semantics without running a renderer.
Exit successfully when the archive and drawing pass validation.";

pub(super) fn read(path: &Path) -> Result<SceneArchive, String> {
    let input =
        File::open(path).map_err(|error| format!("failed to open {}: {error}", path.display()))?;
    SceneArchive::read_from(BufReader::new(input))
        .map_err(|error| format!("failed to read archive {}: {error}", path.display()))
}

pub(super) fn rebuild(archive: &SceneArchive, path: &Path) -> Result<Scene, String> {
    archive
        .to_scene()
        .map_err(|error| format!("failed to rebuild scene from {}:\n{error}", path.display()))
}

pub(super) fn inspect(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let path = archive_path(args, INSPECT_HELP)?;
    let archive = read(&path)?;
    write_inventory(&archive, &mut io::stdout().lock())
        .map_err(|error| format!("failed to write archive inventory: {error}"))
}

pub(super) fn validate(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let path = archive_path(args, VALIDATE_HELP)?;
    let archive = read(&path)?;
    rebuild(&archive, &path)?;
    writeln!(
        io::stdout().lock(),
        "Valid scene archive: {}",
        path.display()
    )
    .map_err(|error| format!("failed to write validation result: {error}"))
}

fn archive_path(mut args: impl Iterator<Item = OsString>, help: &str) -> Result<PathBuf, String> {
    match (args.next(), args.next()) {
        (Some(path), None) => Ok(path.into()),
        _ => Err(help.to_owned()),
    }
}

fn write_inventory(archive: &SceneArchive, out: &mut impl Write) -> io::Result<()> {
    let summary = archive.summary();
    writeln!(out, "Format: .imgscene v{}", summary.version)?;
    match archive.frame_size() {
        Some([width, height]) => writeln!(out, "Frame: {width} × {height} px")?,
        None => writeln!(out, "Frame: unspecified")?,
    }
    writeln!(out, "Subscenes: {}", summary.subscenes)?;
    writeln!(out, "Commands: {}", summary.commands)?;
    writeln!(out, "Draws: {}", summary.draws)?;
    writeln!(out, "Font resources: {}", summary.fonts)?;
    writeln!(out, "Image resources: {}", summary.images)?;

    let mut contexts = archive.contexts().peekable();
    if contexts.peek().is_none() {
        return writeln!(out, "Contexts: none");
    }
    writeln!(out, "Contexts:")?;
    for annotation in contexts {
        match annotation.subscene {
            Some(index) => write!(out, "  subscene {index}")?,
            None => write!(out, "  root")?,
        }
        write!(
            out,
            " command {}: {}",
            annotation.command_index,
            annotation.context.to_string().escape_debug()
        )?;
        if let Some(source) = annotation.context.source {
            write!(
                out,
                " @ {}:{}:{}",
                source.file.escape_debug(),
                source.line,
                source.column
            )?;
        }
        writeln!(out)?;
    }
    Ok(())
}
