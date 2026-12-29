# Smoke test

Manual checks before the release, on top of CI. Each stage of [docs/PLAN.md](docs/PLAN.md) adds the checks of what it builds.

- [ ] The installer, the shortcut and the window show the PeltIt icon.
- [ ] SmartScreen and Gatekeeper behave as the README describes.
- [ ] Light and dark themes, Russian and English switch without a restart.
- [ ] Uninstalling leaves no files, folders or registry keys behind.
- [ ] The tour is offered at the first start and passed to the end with the mouse, then with the keyboard only.
- [ ] A panel is dragged by its tab to every side of another panel; the layout is the same after a restart.
- [ ] A saved problem report holds no private names.
- [ ] A High-Poly and a Low-Poly are dropped, baked, corrected with the brush and saved with the mouse only.
- [ ] The window turns the model smoothly while a 4K bake runs.
- [ ] A material is dragged from the library onto the model, an island and a part; the menu opens by the pointer.
- [ ] A slider of a material moves smoothly, and the model follows it.
- [ ] Nodes are joined, moved, copied and removed on the canvas with the mouse only.
- [ ] A real `.sbsar` and `.sbs` become materials with Substance 3D Designer or the Automation Toolkit; its limits are written down.
- [ ] The packed textures look the same in Unreal, Unity and Godot as in the view.
- [ ] The export opens in Unreal with its script, in Unity by itself and in Godot, with the material on the model and the relief the right way out.
- [ ] Models and textures are dragged from the export dialog to the Content Browser and to a folder; the window takes clicks as before afterwards.
- [ ] With the updates on, a changed material appears in the engine by itself.
- [ ] On the pipeline page nodes are dragged from the list, joined, framed and run with the mouse only; the wheel zooms to the pointer.
- [ ] A model saved by Blender into the watched folder is baked by itself; an idle watch takes no processor time.
- [ ] `peltit info` and `peltit run` print into PowerShell, cmd and a pipe with the released program; Ctrl+C ends `--watch`.
- [ ] Every network is downloaded, used and removed on Windows, macOS and Linux; a cut connection leaves nothing half done.
- [ ] The assistant answers through Ollama and LM Studio, proposes a change and runs a pipeline; Stop ends it at once.
- [ ] Claude Desktop works with the released program through `peltit mcp`, only in the opened folders.
- [ ] The add-on is dropped into Blender 4.2 and the newest one on Windows, macOS and Linux; a model is sent, edited in the edit mode and updated; either program is restarted and they find each other.
- [ ] A map is opened in PixelIt, changed and saved both ways; the model follows. Without PixelIt the window tells how to find it.
- [ ] The tour “The first asset” is passed from the first start to the end with the mouse, with real dialogs.
- [ ] A turn is saved as GIF and MP4 and plays in the usual players; on macOS and Linux MP4 is checked with ffmpeg and without it.
- [ ] With a broken graphics driver the window opens with software rendering.
