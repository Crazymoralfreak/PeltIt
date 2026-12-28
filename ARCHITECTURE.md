# Architecture

PeltIt is one Rust workspace: a window on egui and wgpu, a command line and an MCP server over the same code. The plan and the reasons behind it are in [docs/PLAN.md](docs/PLAN.md) (Russian).

Rules that shape the code:

- A project holds one typed graph. Pages, the canvas, the command line and the assistant all edit and run that graph.
- Results are cached by the hash of their inputs and settings, so changing one map recomputes only what depends on it.
- Files, computation and network never run on the interface thread.
- Library crates deny `unwrap`, `expect` and `panic`; `unsafe` lives only in thin wrappers.
- Colours and sizes come from `peltit-ui-kit`, text from the Fluent files of `peltit-i18n`.
