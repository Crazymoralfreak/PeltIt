// SPDX-License-Identifier: Apache-2.0

//! The `peltit` executable: it opens the window, or runs a command.

// No console window behind the application on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::Parser;
use peltit_cli::Command;

#[derive(Parser)]
#[command(
    name = "peltit",
    version,
    about = "PeltIt: UV, baking and textures for game assets",
    after_help = "Without a command it opens the window. Commands end with 0 when all went well, 1 when a file failed and 2 when the command makes no sense.",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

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
    // The window starts the program once more for the neural networks.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == peltit_worker::ARGUMENT)
    {
        return match peltit_worker::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    // Also for the help and for what clap finds wrong.
    if std::env::args_os().len() > 1 {
        peltit_system::attach_console();
    }
    let cli = Cli::parse();
    if let Some(command) = cli.command {
        return match peltit_settings::Paths::detect() {
            Ok(paths) => {
                let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
                peltit_cli::run(command, &paths, &mut out, &mut err).into()
            }
            Err(e) => {
                eprintln!("peltit: {e}");
                ExitCode::FAILURE
            }
        };
    }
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
