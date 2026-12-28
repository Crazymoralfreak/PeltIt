// SPDX-License-Identifier: Apache-2.0
//! Compiles xatlas and the C functions over it.

fn main() {
    println!("cargo::rerun-if-changed=vendor");
    println!("cargo::rerun-if-changed=src/shim.cpp");
    cc::Build::new()
        .cpp(true)
        .std("c++14")
        .include("vendor")
        .file("vendor/xatlas.cpp")
        .file("src/shim.cpp")
        // Assertions of the library would end the whole program.
        .define("NDEBUG", None)
        .opt_level(2)
        .warnings(false)
        .compile("peltit_xatlas");
}
