# Architecture

PeltIt is one Rust workspace: a window on egui and wgpu, a command line and an MCP server over the same code. The plan and the reasons behind it are in [docs/PLAN.md](docs/PLAN.md) (Russian).

Rules that shape the code:

- A project holds one typed graph. Pages, the canvas, the command line and the assistant all edit and run that graph.
- Results are cached by the hash of their inputs and settings, so changing one map recomputes only what depends on it.
- Files, computation and network never run on the interface thread.
- Library crates deny `unwrap`, `expect` and `panic`; `unsafe` lives only in thin wrappers.
- Colours and sizes come from `peltit-ui-kit`, text from the Fluent files of `peltit-i18n`.

## Crates

| Crate | What it does |
|---|---|
| `peltit` | The executable |
| `peltit-app` | The window: pages, panels, tours, the journal, writing files |
| `peltit-ui-kit`, `peltit-i18n`, `peltit-help` | Colours and controls, texts, help articles |
| `peltit-project` | The graph of an asset, the file `.peltit`, undo |
| `peltit-mesh` | Reads FBX, OBJ, glTF and STL; checks and repairs; writes GLB and OBJ |
| `peltit-uv` | Seams, LSCM and ABF++, packing, UDIM, stretch |
| `peltit-xatlas` | A safe wrapper over the xatlas sources |
| `peltit-render` | The camera and the 3D view, drawn into a texture |
| `peltit-settings`, `peltit-secrets`, `peltit-redact`, `peltit-system`, `peltit-update` | Settings and folders, keyring, private names, the system, updates |
| `probes`, `xtask` | Measurements, checks and release tools |

## How a model gets on the screen

1. The page asks for a file. A thread reads it, checks it and makes the vertices for the graphics card.
2. The window takes the result and makes a step in the history of the project. The project holds only paths and settings.
3. `Asset::sync` compares the project with the models in memory. After undo, redo or opening a project it takes models from a small cache or reads them again.
4. The view draws into a texture only when something it depends on has changed, so a quiet window draws nothing.

Meshes are in metres, right-handed, with Y up. Readers convert to that; exporters will convert back.

## Unsaved work

Every step is also written to a copy in the data folder, next to a file that stays locked while the program runs. A copy whose lock is free was left by a crash, and the next start offers to restore it.
