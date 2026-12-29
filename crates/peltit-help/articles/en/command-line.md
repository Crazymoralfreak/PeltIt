# Command line

The same program works without a window. Open a terminal in the folder of PeltIt.

```
peltit run "Unreal Engine 5" models --out Game/Assets
peltit bake --low sword_low.fbx --high sword_high.fbx --size 2048
peltit info sword_low.fbx
```

| Command | What it does |
|---|---|
| `run` | Runs a recipe or a project for files and folders |
| `bake` | Bakes maps from a High-Poly to a Low-Poly |
| `unwrap` | Makes a new UV |
| `texture` | Makes PBR maps from photos |
| `upscale` | Makes textures larger with a neural network |
| `models` | Lists, downloads and removes neural networks |
| `pack` | Packs maps into the channels of one file |
| `export` | Writes models and textures for an engine |
| `recipes` | Lists the recipes |
| `info` | Shows what is in a file |
| `mcp` | Serves the tools of PeltIt to programs with MCP |

Useful options:

- `--out`: the folder for the files;
- `--replace`: replace files that are in the way;
- `--draft`: a fast draft;
- `--watch` of `run`: watch the folder until Ctrl+C;
- `--json`: output for other programs.

`peltit run --help` shows all options of a command.

The exit code is 0 if all went well, 1 if a file failed and 2 if the command itself is wrong.
