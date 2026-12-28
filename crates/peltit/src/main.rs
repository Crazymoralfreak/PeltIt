// SPDX-License-Identifier: Apache-2.0

//! The `peltit` executable: it opens the window.

// No console window behind the application on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::Parser;

#[derive(Parser)]
#[command(name = "peltit", version)]
struct Cli {
    /// A project or models to open.
    files: Vec<PathBuf>,

    /// Draw without the graphics card, for machines whose driver fails.
    #[arg(long)]
    software_render: bool,

    /// Start, stay idle for a few seconds, write the start time, idle
    /// frames and memory to FILE as JSON, and close.
    #[arg(long, value_name = "FILE", hide = true)]
    measure: Option<PathBuf>,
}

fn main() -> ExitCode {
    let started = Instant::now();
    let cli = Cli::parse();
    // The window may change the folder; a name given here must hold.
    let files = cli
        .files
        .iter()
        .map(|f| std::path::absolute(f).unwrap_or_else(|_| f.clone()));
    let files = files.collect();
    let measure = cli.measure.map(|out| peltit_app::Measure { out, started });
    match peltit_app::run(cli.software_render, measure, files) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("peltit: {e}");
            ExitCode::FAILURE
        }
    }
}
