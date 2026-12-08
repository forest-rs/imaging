// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The Imaging command-line tool.

use std::ffi::OsString;
use std::process::ExitCode;

mod replay;

const HELP: &str = "\
Usage: imaging <command>

Commands:
  replay   Render a scene archive to PNG

Use imaging <command> --help for command options.";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let command = args.next().unwrap_or_else(|| OsString::from("--help"));
    match command.to_str() {
        Some("--help" | "-h") => println!("{HELP}"),
        Some("--version" | "-V") => println!("imaging {}", env!("CARGO_PKG_VERSION")),
        Some("replay")
            if args
                .peek()
                .is_some_and(|arg| arg == "--help" || arg == "-h") =>
        {
            println!("{}", replay::HELP);
        }
        Some("replay") => {
            if let Err(error) = replay::run(args) {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        }
        _ => {
            eprintln!("unknown command {command:?}\n\n{HELP}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
