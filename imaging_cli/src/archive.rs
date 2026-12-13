// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Read, inspect, and validate archives independently of any renderer.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};

use imaging::record::{PaintBounds, PaintBoundsEstimate, Scene};
use imaging::{ContextKindRef, ContextValueRef, MaskColorSpace, MaskMode};
use imaging_scene_io::SceneArchive;
use serde_json::{Value, json};

mod details;

#[derive(Clone, Copy, Default)]
struct Details {
    draws: bool,
    text: bool,
    resources: bool,
}

pub(super) const INSPECT_HELP: &str = "\
Usage: imaging inspect [--json] [--bounds] [--draws] [--resources] [--text] <archive.imgscene>

List the stored commands, resources, masks, and authored context of an archive.
Counts include any subscenes. Use --json for machine-readable output.
Use --draws for draw operands and context links, --resources for font and image metadata.
Use --text to disclose optional glyph source text and shaping clusters.
Use --bounds to rebuild and validate the scene and report its geometric extent.";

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
    let mut args = args.peekable();
    let mut json = false;
    let mut bounds = false;
    let mut details = Details::default();
    while let Some(flag) = args.next_if(|s| s.as_encoded_bytes().starts_with(b"--")) {
        match flag.to_str() {
            Some("--") => break,
            Some("--text") if !details.text => details.text = true,
            Some("--draws") if !details.draws => details.draws = true,
            Some("--resources") if !details.resources => details.resources = true,
            Some("--json") if !json => json = true,
            Some("--bounds") if !bounds => bounds = true,
            _ => return Err(INSPECT_HELP.into()),
        }
    }
    let path = archive_path(args, INSPECT_HELP)?;
    let archive = read(&path)?;
    let bounds = if bounds {
        let scene = rebuild(&archive, &path)?;
        Some(Bounds {
            conservative: scene.paint_bounds().map_err(|e| e.to_string())?,
            estimate: scene.estimate_paint_bounds().map_err(|e| e.to_string())?,
        })
    } else {
        None
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    let result = if json {
        write_json(&archive, bounds, details, &mut out)
    } else {
        write_inventory(&archive, bounds, details, &mut out)
    };
    result
        .and_then(|()| out.flush())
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

#[derive(Clone, Copy)]
struct Bounds {
    conservative: PaintBounds,
    estimate: PaintBoundsEstimate,
}

fn write_inventory(
    archive: &SceneArchive,
    bounds: Option<Bounds>,
    details: Details,
    out: &mut impl Write,
) -> io::Result<()> {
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

    if let Some(bounds) = bounds {
        writeln!(out, "Geometric bounds: {:?}", bounds.conservative)?;
        writeln!(out, "Preview estimate: {:?}", bounds.estimate)?;
    }

    for mask in archive.masks() {
        write!(out, "Mask: ")?;
        match mask.subscene {
            Some(index) => write!(out, "subscene {index}")?,
            None => write!(out, "root")?,
        }
        writeln!(
            out,
            " command {} uses subscene {} ({}, transform {:?})",
            mask.command_index,
            mask.mask_subscene,
            mask_mode(mask.mode),
            mask.transform.as_coeffs()
        )?;
    }

    if details.resources {
        for resource in archive.resources() {
            details::write_resource(out, resource)?;
        }
    }
    if details.draws {
        for draw in archive.draws() {
            details::write_draw(out, draw)?;
        }
    }

    if details.text {
        let mut found = false;
        for (draw, source) in details::text_runs(archive) {
            found = true;
            details::write_text(out, &draw, source)?;
        }
        if !found {
            writeln!(out, "Source text: none")?;
        }
    }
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
        if (details.draws || details.text)
            && let Some(parent) = annotation.parent_command_index
        {
            write!(out, " (parent command {parent})")?;
        }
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

fn mask_mode(mode: MaskMode) -> &'static str {
    match mode {
        MaskMode::Alpha => "alpha",
        MaskMode::Luminance {
            color_space: MaskColorSpace::Srgb,
        } => "luminance",
        MaskMode::Luminance {
            color_space: MaskColorSpace::LinearSrgb,
        } => "linear_luminance",
    }
}

fn write_json(
    archive: &SceneArchive,
    bounds: Option<Bounds>,
    details: Details,
    out: &mut impl Write,
) -> io::Result<()> {
    let summary = archive.summary();
    let inventory = json!({
        "version": summary.version,
        "frame": archive.frame_size().map(|[width, height]| json!({"width":width, "height":height})),
        "commands": summary.commands,
        "draws": summary.draws,
        "subscenes": summary.subscenes,
        "fonts": summary.fonts,
        "images": summary.images,
    });
    write!(out, r#"{{"schema_version":1,"archive":{inventory}"#)?;
    if let Some(bounds) = bounds {
        let rect = |r: imaging::kurbo::Rect| json!([r.x0, r.y0, r.x1, r.y1]);
        let conservative = match bounds.conservative {
            PaintBounds::Empty => json!({"kind":"empty"}),
            PaintBounds::Unknown => json!({"kind":"unknown"}),
            PaintBounds::Bounded(r) => json!({"kind":"bounded","rect":rect(r)}),
        };
        let estimate = match bounds.estimate {
            PaintBoundsEstimate::Empty => json!({"kind":"empty"}),
            PaintBoundsEstimate::Unknown => json!({"kind":"unknown"}),
            PaintBoundsEstimate::Estimated(r) => json!({"kind":"estimated","rect":rect(r)}),
        };
        write!(
            out,
            r#","bounds":{{"conservative":{conservative},"estimate":{estimate}}}"#
        )?;
    }

    write_array(
        out,
        "masks",
        archive.masks().map(|mask| {
            json!({
                "subscene": mask.subscene,
                "command_index": mask.command_index,
                "mask_subscene": mask.mask_subscene,
                "mode": mask_mode(mask.mode),
                "transform": mask.transform.as_coeffs(),
            })
        }),
    )?;
    write_array(
        out,
        "contexts",
        archive.contexts().map(|annotation| {
            let mut value = context_json(annotation);
            if details.draws || details.text {
                value["parent_command_index"] = json!(annotation.parent_command_index);
            }
            value
        }),
    )?;
    if details.draws {
        write_array(out, "draws", archive.draws().map(details::draw_json))?;
    }
    if details.text {
        write_array(
            out,
            "text",
            details::text_runs(archive).map(|(draw, source)| details::text_json(&draw, source)),
        )?;
    }
    if details.resources {
        write_array(
            out,
            "resources",
            archive.resources().map(details::resource_json),
        )?;
    }
    writeln!(out, "}}")
}

// Stream one item at a time, even for archives with many draws.
fn write_array(
    out: &mut impl Write,
    name: &str,
    values: impl Iterator<Item = Value>,
) -> io::Result<()> {
    write!(out, r#","{name}":["#)?;
    for (i, value) in values.enumerate() {
        if i != 0 {
            out.write_all(b",")?;
        }
        serde_json::to_writer(&mut *out, &value)?;
    }
    out.write_all(b"]")
}

fn context_json(annotation: imaging_scene_io::ArchivedContext<'_>) -> Value {
    let context = annotation.context;
    let (kind, name) = match context.kind {
        ContextKindRef::Label => ("label", None),
        ContextKindRef::Widget => ("widget", None),
        ContextKindRef::ChildIndex => ("child_index", None),
        ContextKindRef::Slot => ("slot", None),
        ContextKindRef::Named(name) => ("named", Some(name)),
    };
    // Decimal strings round-trip even through JSON readers backed by doubles.
    let (value_type, value) = match context.value {
        ContextValueRef::Str(s) => ("str", json!(s)),
        ContextValueRef::U64(n) => ("u64", json!(n.to_string())),
        ContextValueRef::I64(n) => ("i64", json!(n.to_string())),
        ContextValueRef::Usize(n) => ("usize", json!(n.to_string())),
        ContextValueRef::Bool(b) => ("bool", json!(b)),
    };
    json!({
        "subscene": annotation.subscene,
        "command_index": annotation.command_index,
        "kind": kind,
        "name": name,
        "value_type": value_type,
        "value": value,
        "source": context.source.map(|s| json!({"file":s.file,"line":s.line,"column":s.column})),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::ContextRef;

    #[test]
    fn nested_masks_report_the_containing_group_and_source_scene() {
        use imaging::{GroupRef, MaskRef, Painter, kurbo::Affine};
        let mut scene = Scene::new();
        let mut inner = Scene::new();
        Painter::new(&mut inner).with_group(
            GroupRef::new().with_mask(MaskRef::new(MaskMode::Alpha, &Scene::new())),
            |_| {},
        );
        let mode = MaskMode::Luminance {
            color_space: MaskColorSpace::LinearSrgb,
        };
        Painter::new(&mut scene).with_group(
            GroupRef::new()
                .with_mask_transformed(MaskRef::new(mode, &inner), Affine::translate((3., 5.))),
            |_| {},
        );
        let archive = SceneArchive::capture(&scene, 8, 8).unwrap();
        let mut bytes = Vec::new();
        write_json(&archive, None, Details::default(), &mut bytes).unwrap();
        let report: Value = serde_json::from_slice(&bytes).unwrap();
        let masks = report["masks"].as_array().unwrap();
        assert_eq!(masks.len(), 2);
        assert!(masks[0]["subscene"].is_null());
        assert_eq!(masks[0]["command_index"], 0);
        assert_eq!(masks[0]["mode"], "linear_luminance");
        assert_eq!(masks[0]["transform"], json!([1., 0., 0., 1., 3., 5.]));
        assert_eq!(masks[1]["subscene"], masks[0]["mask_subscene"]);
        assert_eq!(masks[1]["mode"], "alpha");
        let mut text = Vec::new();
        write_inventory(&archive, None, Details::default(), &mut text).unwrap();
        assert!(
            String::from_utf8(text)
                .unwrap()
                .contains("Mask: root command 0 uses subscene")
        );
    }

    #[test]
    fn json_preserves_large_ids_and_escapes_named_contexts() {
        let mut scene = Scene::new();
        scene.push_context_ref(ContextRef::widget(u64::MAX, None));
        scene.push_context_ref(ContextRef::named_bool("a\"b\n", true, None));
        scene.pop_context();
        scene.pop_context();
        let archive = SceneArchive::capture(&scene, 8, 8).unwrap();
        let mut bytes = Vec::new();
        write_json(
            &archive,
            Some(Bounds {
                conservative: scene.paint_bounds().unwrap(),
                estimate: scene.estimate_paint_bounds().unwrap(),
            }),
            Details::default(),
            &mut bytes,
        )
        .unwrap();
        let report: Value = serde_json::from_slice(&bytes).unwrap();
        let contexts = &report["contexts"];
        assert_eq!(contexts[0]["value_type"], "u64");
        assert_eq!(contexts[0]["value"], u64::MAX.to_string());
        assert_eq!(contexts[1]["kind"], "named");
        assert_eq!(contexts[1]["name"], "a\"b\n");
        assert_eq!(contexts[1]["value"], true);
        assert_eq!(report["bounds"]["conservative"]["kind"], "empty");
    }
}
