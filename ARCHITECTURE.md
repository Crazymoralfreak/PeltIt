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
| `peltit-cli` | The commands of the terminal; same work as the window |
| `peltit-work` | Runs a pipeline: tasks, cache, trace, writing, recipes of the program, the watched folder |
| `peltit-ui-kit`, `peltit-i18n`, `peltit-help` | Colours and controls, texts, help articles |
| `peltit-project` | The graph of an asset, the file `.peltit`, undo |
| `peltit-mesh` | Reads FBX, OBJ, glTF and STL; checks and repairs; writes GLB and OBJ |
| `peltit-uv` | Seams, LSCM and ABF++, packing, UDIM, stretch |
| `peltit-xatlas` | A safe wrapper over the xatlas sources |
| `peltit-bake` | Rays from the Low-Poly to the High-Poly on the graphics card or the processor, all maps, the heat map and the report |
| `peltit-texture` | Images of 16 bits: reads PNG, JPEG and TGA, writes PNG, TGA, TIFF, EXR and DDS; maps from photos, normal maps, packed channels |
| `peltit-graph` | The typed graph of a material and its evaluation, tile by tile with a cache |
| `peltit-material` | The library, `.peltmat`, folders of maps, MaterialX, glTF, Substance through the user's own tool; materials worn by a model |
| `peltit-engines` | Presets of the engines as TOML, names of files, the scripts and materials the engines read |
| `peltit-render` | The camera and the 3D view, drawn into a texture |
| `peltit-show` | Pictures and turns of an asset as PNG, GIF and MP4, drawn by `peltit-render` |
| `peltit-examples` | The example assets, made by code |
| `peltit-ai` | The catalogue of networks, their download and check, the process that runs them, talking to a language model |
| `peltit-worker` | That process: ONNX Runtime and Open Image Denoise. The same executable started with another argument |
| `peltit-tools` | What an agent can do in PeltIt, its limits, the loop of the assistant, the saved chats |
| `peltit-mcp` | The Model Context Protocol: PeltIt as a server and as a client |
| `peltit-live` | The server for Blender on this computer; its add-on is in `blender/peltit_link` |
| `peltit-settings`, `peltit-secrets`, `peltit-redact`, `peltit-system`, `peltit-update` | Settings and folders, keyring, private names, the system, updates |
| `probes`, `xtask` | Measurements, checks and release tools |

## How other programs take part

1. `peltit-live` listens on `127.0.0.1` while the user has the link on. What it says is in [docs/LINK.md](docs/LINK.md).
2. A model from Blender becomes a file and takes the usual way of a source. An update writes the same file and reads it again: no step in the history, all settings stay.
3. A map for PixelIt is a copy in a folder of its own. `peltit_work::touch` waits for system events of that folder and brings back whatever picture was saved there; the files of the user are never written over.

## How a model gets on the screen

1. The page asks for a file. A thread reads it, checks it and makes the vertices for the graphics card.
2. The window takes the result and makes a step in the history of the project. The project holds only paths and settings.
3. `Asset::sync` compares the project with the models in memory. After undo, redo or opening a project it takes models from a small cache or reads them again.
4. The view draws into a texture only when something it depends on has changed, so a quiet window draws nothing.

## How maps are baked

1. The project keeps the settings; maps are made only when the user asks. `Asset::tend_bake` waits for the models and the UV, then starts a thread.
2. `Baker` keeps the search trees of the last models, so another bake of the same models does not build them again. A map whose settings did not change is taken from the last result.
3. The graphics card works in tiles, so a bake can be cancelled and the window stays alive. If it fails, the processor goes on and the report tells why. The processor is the reference: a test compares both for every map.
4. The view and the Maps panel share one picture, prepared aside. Tangents for the view come from the same MikkTSpace code as those of the maps.
5. Files are written next to their final name and renamed; the models and textures of the project are never written over.

## How materials become textures

1. A project keeps the materials on the Low-Poly: a graph for each, its place, repeats and the changes of its channels. Images stay where they are; only their paths are kept.
2. `Asset::tend_dress` starts a thread once something has changed. The graphs are evaluated in the UV space of the asset on the processor, together with the baked normal and AO, into one set of maps per tile.
3. The view shows these same maps, so what is seen is what is written: at most 2048 pixels on the screen, 512 while a slider moves, the full size in the files.
4. Files of materials are not trusted: sizes are limited, paths cannot leave the archive, and a test damages them at random.
5. `sbsrender` of Adobe is only ever run by a button in the window, because its licence wants a person behind each run. The command line, batches, watched folders and the assistant must not call `peltit_material::substance`.

Meshes are in metres, right-handed, with Y up. Readers convert to that; exporters will convert back.

## Unsaved work

Every step is also written to a copy in the data folder, next to a file that stays locked while the program runs. A copy whose lock is free was left by a crash, and the next start offers to restore it.

## How an asset gets into an engine

1. A preset of `peltit-engines` says which files there are, how they are named and what each channel holds. It knows nothing of the window.
2. The dialog shows what `Asset::findings` found. The fixes are ordinary steps of the project, so they can be undone.
3. A thread counts the materials for each level and tile, the same way as for the view, and writes the files. A file whose content did not change is not written again.
4. The program remembers when it wrote a file. If another program has touched it since, the window asks before it is replaced.
5. The model has the very triangles its maps were baked on.

## How a pipeline runs

1. The project is a typed graph (`peltit-project`). The cards of the asset page and the canvas change the same nodes; a recipe is that graph without the user's files.
2. `peltit_work::run::Runner` takes the graph and a list of tasks, one per asset. It goes over the nodes in their order and tells every step as an event; the window, the batch, the watched folder and the command line all use it.
3. What a node made is kept under a key of its settings and of all before it, so only what changed is done again.
4. Files that the runner did not write itself, or that were changed since, are not replaced unless asked for.
5. Files on other computers are read only if the user has picked them; a graph from somebody else cannot do that. `sbsrender` is never started from here.

## How neural networks run

1. `peltit_ai::catalog` holds the exact address, size and hash of every file. Nothing else can be downloaded, and nothing is until the user asks.
2. The networks run in a second process, so a crash of a driver or of a library does not take the project down. A cancelled job ends that process.
3. If the graphics card fails, the same work is done on the processor.

## How the assistant works

1. The window starts a thread with its own `Runner`. The thread sees the project and the settings through a snapshot that the window refreshes; it never changes them.
2. `peltit_tools::Tools` holds all that an agent can do. The assistant and `peltit mcp` use the same tools with the same limits from the settings: folders, replacing, deleting, downloads, servers elsewhere. All are closed at first.
3. A change of the graph goes to the window as a proposal. Accepted, it is one step of the history; if the project has changed meanwhile, it is refused.
4. Tools of other MCP servers are asked about before each call, unless the user has allowed that tool for good.
5. Keys lie in the keyring under the host they belong to, so a new address does not get the old key. What looks like a key or an e-mail address is taken out of messages to other computers. A key never travels over plain http to another computer.
