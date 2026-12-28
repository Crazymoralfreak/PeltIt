# Export to an engine

The button **Export** on the asset page writes the model, the textures and the files an engine makes the material from.

1. Choose the engine: Unreal Engine 5, Unity URP, Unity HDRP, Godot 4 or plain glTF.
2. Choose a folder. For Unity and Godot take one inside of the project, then the engine notices the files by itself.
3. Look at the check and press **Fix all** or **Export as is**.

## The check

PeltIt looks at overlaps and gaps in the UV, the density, faults in the geometry, the maps, the colour space and the video memory. A problem has the button **Fix** beside it if the program can solve it. Every fix can be undone.

The model is written with the very triangles the maps were baked on.

## Unreal Engine 5

Turn on the plugin **Python Editor Script Plugin**. Choose **Tools > Execute Python Script** and the file `import_to_unreal.py` from the folder of the export. The script imports the textures and models and makes the material. Run it again to update the asset.

## Unity

Export to a folder inside of `Assets`. The file `PeltItImporter.cs` in the folder `Editor` sets up the textures, makes the materials and gives them to the models. The menu **Tools > PeltIt** does the same by hand.

The model is written as OBJ. Only a GLB keeps the skeleton, weights and shape keys, and Unity needs the free package glTFast for it.

## Godot 4

Export to a folder of the project. The materials are written as `.tres` files.

## Updates after changes

Turn on **Update the files after every change**. While the program is open, it writes only the files that changed. If another program has changed a file, PeltIt asks first.

## Your own presets

**Files and names** has the kind of the textures and the model, the names and the folders. **Keep as my own preset** in the list of engines keeps these settings for other assets. A preset is a text file, `.toml`, where the set of textures can be changed too.
