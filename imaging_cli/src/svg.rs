// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render an SVG document and report SVG lowering diagnostics.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};

use imaging::{Painter, record::Scene};
use imaging_scene_io::{SceneArchive, replay_dimensions};
use svg_imaging::{ParseOptions, RenderOptions, SvgDocument};

use crate::render::Backend;

pub(super) const HELP: &str = "\
Usage: imaging render-svg [--backend skia|tiny-skia|vello-cpu|vello-hybrid] [--font <file>] [--capture <file.imgscene>] <input.svg> <output.png>

Render an SVG or SVGZ at its intrinsic size. The default backend is Skia CPU.
Use system fonts by default or supply a font file for reproducible outlines.
Save the drawing before rendering with --capture, even if the backend rejects it.
Print unsupported or approximated SVG features to stderr.";

pub(super) fn run(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let mut args = args.peekable();
    let mut backend = None;
    let mut capture = None;
    let mut font = None;
    while let Some(flag) = args.next_if(|s| s.as_encoded_bytes().starts_with(b"--")) {
        match flag.to_str() {
            Some("--") => break,
            Some("--backend") if backend.is_none() => {
                backend = Some(Backend::parse(&args.next().ok_or(HELP)?)?);
            }
            Some("--capture") if capture.is_none() => {
                capture = Some(PathBuf::from(args.next().ok_or(HELP)?));
            }
            Some("--font") if font.is_none() => {
                font = Some(PathBuf::from(args.next().ok_or(HELP)?));
            }
            _ => return Err(HELP.to_owned()),
        }
    }
    let (Some(input), Some(output), None) = (args.next(), args.next(), args.next()) else {
        return Err(HELP.to_owned());
    };
    let input = Path::new(&input);
    let output = Path::new(&output);
    let sources = [Some(input), font.as_deref()];
    let destinations = [Some(output), capture.as_deref()];
    for path in destinations.into_iter().flatten() {
        if sources
            .into_iter()
            .flatten()
            .any(|source| same_path(source, path))
        {
            return Err(format!("output would overwrite input {}", path.display()));
        }
    }
    if capture
        .as_deref()
        .is_some_and(|path| same_path(path, output))
    {
        return Err("capture and PNG paths must be distinct".into());
    }
    let data = std::fs::read(input)
        .map_err(|error| format!("failed to read SVG {}: {error}", input.display()))?;
    let fonts = font_resolver(font.as_deref())?;
    let mut options = ParseOptions::default();
    options.resolvers.font = &fonts;
    options.options.resources_dir = input.parent().map(Path::to_owned);
    let document = SvgDocument::from_data(&data, &options)
        .map_err(|error| format!("failed to parse {}: {error}", input.display()))?;
    let size = document.tree().size().to_int_size();
    let (width, height) =
        replay_dimensions(size.width(), size.height()).map_err(|error| error.to_string())?;
    let mut scene = Scene::new();
    let report = document
        .render(&mut Painter::new(&mut scene), &RenderOptions::default())
        .map_err(|error| format!("failed to lower {}: {error}", input.display()))?;
    for feature in report.unsupported_features {
        if let Some(id) = feature.node_id {
            eprintln!(
                "warning: SVG feature {:?} at #{id} was approximated or skipped",
                feature.kind
            );
        } else {
            eprintln!(
                "warning: SVG feature {:?} was approximated or skipped",
                feature.kind
            );
        }
    }
    // Backend failures are exactly when the caller needs a reproducer.
    if let Some(path) = capture {
        let archive = SceneArchive::capture(&scene, size.width(), size.height())
            .map_err(|error| format!("failed to capture {}: {error}", input.display()))?;
        let file = File::create(&path)
            .map_err(|error| format!("failed to create {}: {error}", path.display()))?;
        archive
            .write_to(file)
            .map_err(|error| format!("failed to write {}: {error}", path.display()))?;
    }
    backend
        .unwrap_or_default()
        .render_png(&scene, width, height, input, output)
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

fn font_resolver(font: Option<&Path>) -> Result<usvg::FontdbResolver, String> {
    let Some(path) = font else {
        return Ok(usvg::FontdbResolver::system());
    };
    let mut db = usvg::fontdb::Database::new();
    db.load_font_file(path)
        .map_err(|error| format!("failed to load font {}: {error}", path.display()))?;
    let family = db
        .faces()
        .find_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .ok_or_else(|| format!("no usable font in {}", path.display()))?;
    // usvg falls back to the database's serif family if a named face is unavailable.
    db.set_serif_family(family);
    Ok(usvg::FontdbResolver::new(move || db))
}
