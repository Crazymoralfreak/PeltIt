# Materials: the library, nodes and textures for the engine

Choose **Materials** in the **Layout** menu. The **Library** and **Nodes** panels open below, and the **Materials** card at the right.

1. Drag a material from the library onto the model. A menu by the pointer lets you choose where it goes: the whole model, one UV island, or the parts with the same material of the model. A double click puts it on the whole model.
2. In the **Materials** card change the repeats, the offset, the colour and the strength of each channel.
3. Press **Save the textures…** and choose a folder.

Wear and dirt build on the baked maps. If one is missing, PeltIt tells you which to bake.

## Your own materials

**Import** in the library opens:

- a folder or ZIP of textures: PeltIt tells the maps by their names, and you check the guess before they are added;
- `.peltmat`, MaterialX `.mtlx`, glTF and GLB files;
- **a photo:** it gives colour, height, normals, roughness, metal and AO. **Make it seamless** removes the seam where it repeats;
- Substance `.sbsar` and `.sbs`, if Substance 3D Designer or the Automation Toolkit from Adobe is on your computer. PeltIt runs their program only when you press the button.

Smart materials of Substance Painter (`.spsm`) are closed to other programs. Export the maps from Painter and import their folder.

**Save to the library** keeps a material you have adjusted for other models.

A project keeps only the paths of its images. If you delete a material from the library or move the project to another computer, you will have to choose them again.

## Nodes

The **Nodes** panel shows what a material is made of.

- Drag from the output of one node to the input of another to join them. Let go on an empty place to add a new node.
- **Shift** and dragging chooses several nodes. **Ctrl+D** copies, **Delete** removes, **F** shows all.

## Light and comparing

Above the 3D view you can change the light and switch on the line between **before and after**: at its left the model has no material.

The compare button in the **Maps** panel keeps a bake. After the next one the old maps are seen at the left of the line, and the **Baking** card lists the settings that changed.

## Textures for the engine

In **Size and channel packing** choose the size, normals for DirectX, and the packing:

- **ORM** for Unreal, Godot and glTF;
- **MaskMap** for Unity HDRP, **MetallicSmoothness** for Unity URP;
- your own, where you choose each channel.

**Check the packing** unpacks the channels again and compares them with the maps.

## Normal maps

**Import → Edit a normal map…** turns the green channel between DirectX and OpenGL, makes all normals the same length and lays a second map on the first. It needs no model.
