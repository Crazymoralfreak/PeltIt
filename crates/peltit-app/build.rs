// SPDX-License-Identifier: Apache-2.0

//! Packs the fonts that stand behind that of the system: together they are a
//! fortieth of the program.

use std::io::Write;
use std::path::Path;

fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    let out = std::env::var_os("OUT_DIR").ok_or(std::io::ErrorKind::NotFound)?;
    // Windows has a text font of its own.
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let text = if windows {
        &[][..]
    } else {
        epaint_default_fonts::UBUNTU_LIGHT
    };
    for (name, bytes) in [("text", text), ("mono", epaint_default_fonts::HACK_REGULAR)] {
        let file = std::fs::File::create(Path::new(&out).join(name))?;
        let mut packed = flate2::write::DeflateEncoder::new(file, flate2::Compression::best());
        packed.write_all(bytes)?;
        packed.finish()?;
    }
    Ok(())
}
