# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Foundation: settings with a portable mode, light, dark and high contrast themes with contrast checks, Russian and English text, signed updates, secrets in the system keyring. Nothing is released yet.
- The window: navigation, settings with theme cards, accent colour, language, interface size and transitions, one family of icons, shared controls and dialogs, the application icon. If the graphics driver fails, the window opens with software rendering.
- Panels of the asset page that can be moved, resized and hidden, with layouts for UV, baking and painting and the user's own.
- A guided tour of the window that lights one thing and dims the rest; it can be paused and gone on with later.
- Help with search in Russian and English; F1 opens the article for the current page.
- Journal, notes after a crash, and "Report a problem": an archive whose contents are shown before it is saved. Nothing is sent.
- Updates in the window: Update, Later or Skip this version.
- Models: FBX, OBJ, glTF, GLB and STL open from the button or by dropping them, and the High-Poly, Low-Poly and Cage are told apart by the names of the files. Reading runs aside and can be cancelled. Skeletons, weights and shape keys are kept.
- The 3D view: turning, moving and zooming to the pointer, standard views, normals, UV checker, sides of the faces, edges, and the number of the polygon under a click.
- Check of the geometry with the faults lit in the view, and a repair whose result is seen before it is applied.
- Units and the up axis can be chosen for OBJ and STL.
- Projects `.peltit` with undo, recent files and a copy that brings unsaved changes back after a crash.
- A guided tour of the import on a practice model; the project of the user is not touched.
- UV unwrapping: automatic seams, LSCM and ABF++, packing with padding and one density, UDIM, an atlas of several files.
- Seams are edited by clicks in the 3D view: one edge, a way, or a whole line.
- A 2D editor of islands: move, turn, resize, straighten, mirror, align, a stretch map; overlaps are red.
- Export of the Low-Poly with its new UV as GLB and OBJ.
- A guided tour and a help article on seams and UV.
- Baking on the graphics card, or on the processor if the card cannot: normals, AO, curvature, cavity, thickness, ID, position, world space normals and vertex colours in one go; a quick draft and the final maps.
- A heat map of the rays, a report with ways to fix what went wrong, and a brush that corrects the rays where they miss. A cage from a file works too.
- Parts matched by name or material, objects and materials that take no part, decals, one map into the vertex colours.
- Ready textures are brought from the old UV or from the High-Poly to the new UV.
- A Low-Poly made from the High-Poly, and levels of detail that share its maps or get their own.
- One High-Poly baked onto many Low-Poly files.
- Maps on the model in the 3D view, a panel with all maps, and saving them as PNG.
- A guided tour on fixing a bad bake and a help article on baking.
- Materials: a library with search, tags, folders and favourites, and 14 materials to start with. A material is dragged onto the whole model, a UV island, or the parts with one material.
- Import of materials: folders and ZIP archives of textures, `.peltmat`, MaterialX, glTF and GLB. Substance files open through the program of Adobe, if it is installed.
- A material from a photo: colour, height, normals, roughness, metal and AO, seamless if wanted.
- Nodes: procedural patterns, wear and dirt from the baked maps, blending, a small picture on every node.
- A PBR view with five lights and a line between before and after.
- Textures as PNG with channels packed as ORM, MRAO, MRAE, for Unity or in one's own way, and a check of the packing.
- A tool for normal maps: DirectX and OpenGL, length, a second map laid on the first.
- Two bakes compared, with a list of the settings that changed.
- A guided tour and a help article on materials.
- Export to Unreal Engine 5, Unity URP and HDRP, Godot 4 and glTF: the model, the textures and the files an engine makes the material from. The user's own presets are text files.
- A check of the asset before the export: UV, density, geometry, maps, colour space and video memory. A button beside a problem fixes most of them.
- Textures as PNG, TGA, TIFF, EXR and DDS packed with BC7, BC5 and BC4.
- Exported files that follow every change, and dragging them out of the window on Windows and macOS.
- A guided tour and a help article on the export.
- The page “Pipeline”: the steps of an asset as nodes, with checks, retries, folders, frames with notes, stops, running from any step, and a trace with times. What has not changed is not done again.
- Batch: the same steps for many models, pairs found by name, and a watched folder.
- Recipes: pipelines without the user's files, ready ones for the engines and one's own in `.peltrecipe` files.
- Command line: `bake`, `unwrap`, `texture`, `pack`, `export`, `run`, `recipes` and `info`, with `--json` and exit codes.
- A guided tour of the pipeline and help articles on it and on the command line.
- Textures made 2 or 4 times larger with the neural network Real-ESRGAN: in the window, by a node of the pipeline and with the command `upscale`. Normal maps and seamless textures stay right.
- Intel Open Image Denoise takes the noise out of soft maps, so fewer rays are enough.
- The page “Models and AI”: networks are downloaded only by a button, with the size, licence and source shown before, and the files are checked.
- The assistant: answers about the project and the report, builds and runs a pipeline. It works with Ollama, LM Studio or any server that speaks the OpenAI protocol. Changes of the project are shown before they are made, and the user opens folders and risky actions to it.
- MCP: other programs work with PeltIt through `peltit mcp`, and the assistant uses servers of others with a permission for each tool.
- A guided tour of the assistant, and help articles on it and on the networks.
- Painting on the model: layers with masks, groups and blending modes; brush, eraser, fill, stamp, particles, drips and a curve whose points move after painting; symmetry and pen pressure. The strokes go over UV seams and tiles.
- A brush that paints with a material: all channels in one stroke, laid along the UV, from three sides or from the camera. The material and its scale change after painting, and a new UV or a changed unit keeps the painting.
- A brush editor and brush sets in `.peltbrush` files; pictures become shapes of brushes.
- A guided tour and a help article on painting.
- Installers, portable archives, SBOM and `latest.json` are built by the release workflow.
- Texture by description: ComfyUI draws the model from all sides, and the pictures become a layer of their own that the brush can correct. A single place can be drawn from a chosen angle, and where the pictures disagree can be shown.
- PeltIt finds ComfyUI on the computer, starts and stops it, and on Windows can download it with its models. The size, licence and free space are shown first. An address on another computer works only with your permission.
- The download folder can be chosen, also one shared with ComfyUI or PixelIt: files that are there are neither downloaded again nor deleted.
- A live link with Blender 4.2 and newer: an add-on sends models and materials, and changes arrive while you edit. The UV, settings and materials stay, and the maps are baked again.
- Maps open in PixelIt and come back to the model once they are saved there.
- Showcase: a picture, all sides or a turning model as PNG, GIF or MP4, with a live preview, clay and wireframe, backgrounds, transparency and a soft shadow.
- Three examples to open from the empty view: a crate, a shield and a lantern, with everything set up. They are made on the computer and free to use.
- The tour “The first asset”: all the way from a model to the files for an engine. All tours are in one menu, and those passed are marked.
