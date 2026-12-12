// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! SVG import, capture and replay through the command-line tool.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn check(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn replays_pattern_and_text_without_the_original_svg() {
    let input = std::env::temp_dir().join(format!("imaging-pattern-{}.svg", std::process::id()));
    let capture = input.with_extension("imgscene");
    let output = input.with_extension("png");
    let replay = input.with_extension("replay.png");
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../test_assets/fonts/NotoSerif-Regular.ttf");
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='64' height='32'>
        <defs><pattern id='tile' patternUnits='userSpaceOnUse' width='8' height='4'>
            <rect width='4' height='4' fill='#e02010'/>
        </pattern></defs>
        <rect width='64' height='4' fill='url(#tile)'/>
        <text x='2' y='26' font-size='20' font-family='Noto Serif'>Text</text>
    </svg>";

    let mut backends = vec!["skia", "tiny-skia", "vello-cpu"];
    if std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() == Ok("yes") {
        backends.push("vello-hybrid");
    }
    for backend in backends {
        fs::write(&input, svg).unwrap();
        check(
            Command::new(env!("CARGO_BIN_EXE_imaging"))
                .args(["render-svg", "--capture"])
                .arg(&capture)
                .args(["--backend", backend, "--font"])
                .arg(&font)
                .arg(&input)
                .arg(&output)
                .output()
                .unwrap(),
        );
        fs::remove_file(&input).unwrap();

        check(
            Command::new(env!("CARGO_BIN_EXE_imaging"))
                .args(["replay", "--backend", backend])
                .arg(&capture)
                .arg(&replay)
                .output()
                .unwrap(),
        );
        let direct = image::open(&output).unwrap().into_rgba8();
        let round_trip = image::open(&replay).unwrap().into_rgba8();
        assert_eq!(direct.dimensions(), (64, 32));
        assert_eq!(direct.get_pixel(17, 2).0, [224, 32, 16, 255]);
        assert_eq!(direct.get_pixel(22, 2).0[3], 0);
        assert!(
            direct.rows().skip(5).flatten().any(|pixel| pixel[3] != 0),
            "missing text on {backend}"
        );
        assert!(direct == round_trip, "capture changed pixels on {backend}");
        for path in [&capture, &output, &replay] {
            fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn backend_failure_leaves_a_replayable_capture() {
    let input = std::env::temp_dir().join(format!("imaging-filter-{}.svg", std::process::id()));
    let capture = input.with_extension("imgscene");
    let output = input.with_extension("png");
    fs::write(
        &input,
        "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'>
        <defs><filter id='tint'><feColorMatrix type='saturate' values='0.2'/></filter></defs>
        <rect width='16' height='16' fill='red' filter='url(#tint)'/>
    </svg>",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_imaging"))
        .args(["render-svg", "--backend", "vello-cpu", "--capture"])
        .arg(&capture)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    fs::remove_file(input).unwrap();
    let message = String::from_utf8(result.stderr).unwrap();
    assert!(
        !result.status.success() && message.contains("filter"),
        "{message}"
    );
    assert!(!output.exists());
    check(
        Command::new(env!("CARGO_BIN_EXE_imaging"))
            .arg("replay")
            .arg(&capture)
            .arg(&output)
            .output()
            .unwrap(),
    );
    fs::remove_file(capture).unwrap();
    fs::remove_file(output).unwrap();
}

#[test]
fn rejects_a_capture_that_would_overwrite_the_input() {
    let input = std::env::temp_dir().join(format!("imaging-collision-{}.svg", std::process::id()));
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>";
    fs::write(&input, svg).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_imaging"))
        .args(["render-svg", "--capture"])
        .arg(&input)
        .arg(&input)
        .arg(input.with_extension("png"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read_to_string(&input).unwrap(), svg);
    fs::remove_file(input).unwrap();
}
