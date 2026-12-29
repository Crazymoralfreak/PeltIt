# Blender and PixelIt

PeltIt takes models and materials straight from Blender, and hands maps to PixelIt for retouching. The two programs are needed only for this; everything else works without them.

## Connect Blender

Blender 4.2 and newer will do.

1. On the page **Asset** press **Blender** and turn on **Take from Blender**.
2. Press **Save the add-on** and drop the file into the window of Blender. This is needed once.
3. In Blender open the sidebar with the N key, then the tab **PeltIt**, and press **Connect**.

The programs find each other by themselves, also after either of them was restarted. Nothing leaves this computer.

## Send a model

Select objects in Blender and press **High-Poly**, **Low-Poly**, **Cage** or **Decals**. The model comes with its modifiers.

Then edit it as usual: after each pause the changes arrive by themselves, even from the edit mode. The UV, the settings and the materials stay, and the maps are baked again if that is turned on.

- **Bones and shape keys:** such a model is updated once you leave the edit mode.
- **The mesh has changed a lot:** seams set by hand and what is painted may end up in the wrong place. Have a look at them.
- **Another project is open:** updates stop, so that they do not spoil it. Send the model again.

The files are beside the project, in a folder that ends with `_files`. While the project is not saved they are kept in the data folder of PeltIt, and a project saved later reads them from there.

## Send a material

On the same tab choose the size of the maps and press **Send the material**. A material with a Principled BSDF is baked into maps and appears in the library of PeltIt. Subsurface, transparency and other properties without a map do not come along.

## Retouch a map in PixelIt

- **An image of a material:** open the channel in the card **Materials** and press **Open in PixelIt**. PixelIt gets a copy; your file is not changed.
- **A finished map:** in **Size and channel packing** press **Retouch in PixelIt** and choose the channel. The map comes back as the top layer. The model must have one UV tile.

Save the picture in PixelIt, and the model is updated by itself. Both ways work: over the file, and as the new file that PixelIt puts beside it. PeltIt waits for changes while this project is open; after a restart press the button again.

## If it does not work

- **Blender keeps looking for PeltIt:** see that the link is on and only one copy of PeltIt is open.
- **“Different versions”:** save the add-on from this version of PeltIt and install it again.
- **PixelIt was not found:** press **Show PixelIt** and choose its file.
