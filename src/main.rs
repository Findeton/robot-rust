// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

#![deny(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use robot_rust::{cli, registry::Registry};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Suite files or directories.
    #[arg(required_unless_present = "progress")]
    paths: Vec<PathBuf>,
    #[command(flatten)]
    options: cli::Options,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    cli::exit_code(cli::run(
        cli.options,
        &cli.paths,
        Registry::standard(vec![]),
        &mut (),
    ))
}
