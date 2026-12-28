// SPDX-License-Identifier: Apache-2.0

//! The commands of PeltIt, built into the same program as the window:
//!
//! ```text
//! peltit bake --low sword_low.fbx --high sword_high.fbx --unwrap -o out
//! peltit run "Godot 4" models -o game/assets --watch
//! ```
//!
//! They do the same work as the window, by the same code. A result goes to
//! the standard output, what is wrong to the error output.

mod models;
mod pictures;
mod work;

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clap::{Args, Subcommand, ValueEnum};
use peltit_settings::Paths;

/// Everything went well.
pub const DONE: u8 = 0;
/// At least one file failed.
pub const FAILED: u8 = 1;
/// The command makes no sense; clap uses the same number.
pub const USAGE: u8 = 2;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Bake maps from a High-Poly to a Low-Poly
    Bake(BakeArgs),
    /// Make a new UV and write the models with it
    Unwrap(UnwrapArgs),
    /// Make PBR maps from photos
    Texture(TextureArgs),
    /// Make textures larger with a neural network
    Upscale(UpscaleArgs),
    /// List, download or remove the neural networks
    Models(ModelsArgs),
    /// Put grey maps into the channels of one image
    Pack(PackArgs),
    /// Write models with their textures for an engine
    Export(ExportArgs),
    /// Run a recipe or a project
    Run(RunArgs),
    /// List the recipes
    Recipes {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Show what is in models and images
    Info {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Serve the tools of PeltIt to an AI program by the Model Context Protocol
    #[command(
        long_about = "Serve the tools of PeltIt to an AI program by the Model Context Protocol, over the standard streams. What it may do is set in the window: Assistant, Set up."
    )]
    Mcp,
}

/// What all commands that write have in common.
#[derive(Debug, Args)]
pub struct Common {
    /// Replace files that are in the way
    #[arg(long)]
    replace: bool,
    /// Print JSON
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub struct UvArgs {
    /// Side of the map in pixels
    #[arg(short, long, default_value_t = 4096, value_parser = clap::value_parser!(u32).range(16..=16384))]
    size: u32,
    /// Pixels between the islands and around them
    #[arg(long, default_value_t = 16)]
    padding: u32,
    /// Tiles of UDIM
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=100))]
    tiles: u32,
    /// Pixels in a metre; without it the map is filled
    #[arg(long)]
    density: Option<f32>,
}

#[derive(Debug, Args)]
pub struct BakeArgs {
    /// The model that gets the maps
    #[arg(long)]
    low: PathBuf,
    /// The model with the details
    #[arg(long)]
    high: Option<PathBuf>,
    /// Where the rays begin
    #[arg(long)]
    cage: Option<PathBuf>,
    /// Maps, with commas between them
    #[arg(short, long, value_enum, value_delimiter = ',', default_values_t = [MapName::Normal, MapName::Ao, MapName::Curvature])]
    maps: Vec<MapName>,
    /// Make a new UV first
    #[arg(long)]
    unwrap: bool,
    #[command(flatten)]
    uv: UvArgs,
    /// Write for this engine, not only the maps
    #[arg(long)]
    preset: Option<String>,
    /// Green of the normals down, as DirectX has it; a preset knows its own
    #[arg(long, conflicts_with = "preset")]
    directx: bool,
    /// Fast, with a quarter of the size
    #[arg(long)]
    draft: bool,
    /// Take the noise out of the soft maps with Intel Open Image Denoise
    #[arg(long)]
    denoise: bool,
    /// Without the graphics card
    #[arg(long)]
    cpu: bool,
    /// The folder for the files; without it, beside the Low-Poly
    #[arg(short, long)]
    out: Option<PathBuf>,
    #[command(flatten)]
    common: Common,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum MapName {
    Normal,
    Ao,
    Curvature,
    Cavity,
    Thickness,
    Id,
    Position,
    WorldNormal,
    Color,
}

impl std::fmt::Display for MapName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = self.to_possible_value();
        f.write_str(value.as_ref().map_or("", |v| v.get_name()))
    }
}

#[derive(Debug, Args)]
pub struct UnwrapArgs {
    #[arg(required = true)]
    models: Vec<PathBuf>,
    #[command(flatten)]
    uv: UvArgs,
    /// Keep the UV of the file and only pack its islands anew
    #[arg(long)]
    pack_only: bool,
    #[arg(short, long, value_enum, default_value_t = MeshName::Glb)]
    format: MeshName,
    /// The folder for the files; without it, beside each model
    #[arg(short, long)]
    out: Option<PathBuf>,
    #[command(flatten)]
    common: Common,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum MeshName {
    Glb,
    Obj,
}

#[derive(Debug, Args)]
pub struct TextureArgs {
    #[arg(required = true)]
    photos: Vec<PathBuf>,
    /// Without seams when it repeats
    #[arg(long)]
    seamless: bool,
    /// Green of the normals down, as DirectX has it
    #[arg(long)]
    directx: bool,
    /// Strength of the relief
    #[arg(long, default_value_t = 1.0)]
    strength: f32,
    /// How rough an even surface is, from 0 to 1
    #[arg(long, default_value_t = 0.7)]
    roughness: f32,
    #[arg(short, long, value_enum, default_value_t = ImageName::Png)]
    format: ImageName,
    /// The folder for the files; without it, beside each photo
    #[arg(short, long)]
    out: Option<PathBuf>,
    #[command(flatten)]
    common: Common,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ImageName {
    Png,
    Tga,
    Tiff,
    Exr,
    Dds,
}

#[derive(Debug, Args)]
pub struct UpscaleArgs {
    #[arg(required = true)]
    images: Vec<PathBuf>,
    /// How many times larger: 2 or 4
    #[arg(short, long, default_value_t = 2)]
    times: u32,
    /// With the slower model, which draws finer
    #[arg(long)]
    fine: bool,
    /// The images are normal maps
    #[arg(long)]
    normals: bool,
    /// The images repeat, and must do so afterwards
    #[arg(long)]
    seamless: bool,
    /// With 16 bits in a channel, for PNG and TIFF
    #[arg(long)]
    deep: bool,
    /// Without the graphics card
    #[arg(long)]
    cpu: bool,
    /// The folder for the files; without it, beside each image
    #[arg(short, long)]
    out: Option<PathBuf>,
    #[command(flatten)]
    common: Common,
}

#[derive(Debug, Args)]
pub struct ModelsArgs {
    #[command(subcommand)]
    action: Option<ModelAction>,
    /// Print JSON
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Debug, Subcommand)]
pub enum ModelAction {
    /// Download a network and what it needs; sizes and licences are shown
    Install { id: String },
    /// Delete a network
    Remove { id: String },
}

/// Each channel is a file or a number from 0 to 1. After the file may stand
/// which channel of it to take, and that it is upside down:
/// `rough.png:g:invert`.
#[derive(Debug, Args)]
pub struct PackArgs {
    #[arg(short, long, value_name = "SOURCE")]
    red: String,
    #[arg(short, long, value_name = "SOURCE")]
    green: String,
    #[arg(short, long, value_name = "SOURCE")]
    blue: String,
    #[arg(short, long, value_name = "SOURCE")]
    alpha: Option<String>,
    /// With 16 bits in a channel, for PNG and TIFF
    #[arg(long)]
    deep: bool,
    /// The file to write: PNG, TGA, TIFF, EXR or DDS
    #[arg(short, long)]
    out: PathBuf,
    #[command(flatten)]
    common: Common,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    #[arg(required = true)]
    models: Vec<PathBuf>,
    /// The engine: Unreal, Unity URP, Unity HDRP, Godot, glTF or one of yours
    #[arg(long)]
    preset: String,
    /// A material of the library or of the program for the whole model
    #[arg(short, long)]
    material: Option<String>,
    /// Make a new UV first
    #[arg(long)]
    unwrap: bool,
    /// Side of the textures in pixels
    #[arg(short, long, default_value_t = 2048, value_parser = clap::value_parser!(u32).range(16..=16384))]
    size: u32,
    /// The folder of the engine project for the files
    #[arg(short, long)]
    out: PathBuf,
    #[command(flatten)]
    common: Common,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// The name of a recipe, or a .peltrecipe or .peltit file
    recipe: String,
    /// Models and folders with models; `sword_low` and `sword_high` go together
    models: Vec<PathBuf>,
    /// The folders inside the folders too
    #[arg(short, long)]
    deep: bool,
    /// Where the files go, whatever the recipe says
    #[arg(short, long)]
    out: Option<PathBuf>,
    /// Go on and take each model that comes or changes, until Ctrl+C
    #[arg(short, long)]
    watch: bool,
    /// Fast, with a quarter of the size
    #[arg(long)]
    draft: bool,
    /// Without the graphics card
    #[arg(long)]
    cpu: bool,
    #[command(flatten)]
    common: Common,
}

/// Why a command cannot begin.
#[derive(Debug)]
struct Wrong(String);

impl From<String> for Wrong {
    fn from(text: String) -> Self {
        Self(text)
    }
}

type Result<T> = std::result::Result<T, Wrong>;

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Wrong(text.into()))
}

/// Where a command writes.
struct Screen<'a> {
    out: &'a mut (dyn Write + Send),
    err: &'a mut (dyn Write + Send),
}

impl Screen<'_> {
    // A reader that has gone, as `| head` does, is no fault of the work.
    fn say(&mut self, text: impl std::fmt::Display) {
        let _ = writeln!(self.out, "{text}").and_then(|()| self.out.flush());
    }

    fn fault(&mut self, text: impl std::fmt::Display) {
        let _ = writeln!(self.err, "{text}");
    }
}

fn serve(paths: &Paths, to: &mut Screen<'_>) {
    let ai = Arc::new(peltit_ai::Ai::new(paths.models_dir()));
    let file = paths.settings_file();
    let settings = move || peltit_settings::load(&file).0;
    let tools = peltit_tools::Tools {
        runner: Arc::new(Mutex::new(peltit_work::run::Runner::new(Arc::clone(&ai)))),
        paths: paths.clone(),
        ai,
        // Read for each call: the user may change it in the window.
        agents: Arc::new(move || settings().agents),
        host: None,
    };
    let input = std::io::stdin().lock();
    peltit_mcp::serve(&tools, input, &mut to.out);
}

/// Runs a command and tells how the program should end.
pub fn run(
    command: Command,
    paths: &Paths,
    out: &mut (dyn Write + Send),
    err: &mut (dyn Write + Send),
) -> u8 {
    let mut screen = Screen { out, err };
    let to = &mut screen;
    let done = match command {
        Command::Bake(args) => work::bake(args, paths, to),
        Command::Unwrap(args) => work::unwrap(&args, to),
        Command::Texture(args) => pictures::texture(&args, to),
        Command::Upscale(args) => models::upscale(&args, paths, to),
        Command::Models(args) => models::models(&args, paths, to),
        Command::Pack(args) => pictures::pack(&args, to),
        Command::Export(args) => work::export(args, paths, to),
        Command::Run(args) => work::run(args, paths, to),
        Command::Recipes { json } => {
            work::recipes(paths, json, to);
            Ok(true)
        }
        Command::Mcp => {
            serve(paths, to);
            Ok(true)
        }
        Command::Info { files, json } => Ok(pictures::info(&files, json, to)),
    };
    match done {
        Ok(true) => DONE,
        Ok(false) => FAILED,
        Err(Wrong(text)) => {
            screen.fault(format_args!("error: {text}"));
            USAGE
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
