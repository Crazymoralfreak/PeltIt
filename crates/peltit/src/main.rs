// SPDX-License-Identifier: Apache-2.0

//! The `peltit` executable: it opens the window.

// No console window behind the application on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use clap::Parser;

#[derive(Parser)]
#[command(name = "peltit", version)]
struct Cli {
    /// Draw without the graphics card, for machines whose driver fails.
    #[arg(long)]
    software_render: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match peltit_app::run(cli.software_render) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("peltit: {e}");
            ExitCode::FAILURE
        }
    }
}
