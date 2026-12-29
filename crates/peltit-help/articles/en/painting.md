# Painting on the model

Press the brush above the 3D view, or **Paint on the model** in the **Painting** panel. The **Painting** layout puts the panel, the 3D view and the library side by side. A model without a UV gets one by itself.

1. Choose what the brush paints with: **Colour** or **Material**. A click on a material in the library gives it to the brush.
2. Draw on the model. The pointer shows what a touch would leave.
3. Change the layer whenever you like: its material, scale, blending mode and opacity. The strokes stay.

## Tools

| Tool | Key | What it does |
|---|---|---|
| Brush | B | Paints in the picked layer |
| Eraser | E | Erases in the picked layer only |
| Fill | G | Fills the model, a part, a material ID, a UV island or a triangle |
| Stamp | T | Press and pull: the size and the rotation of the print |
| Particles | A | Drops or dust that fly from the brush |
| Drips | D | Drips that run down the model |
| Stroke along a curve | C | Points you can move after painting |
| Mask | M | Hides and reveals parts of a layer |

- **Ctrl** erases, or does the opposite with the eraser and the mask.
- **Shift** draws a straight line from the end of the last stroke.
- **[** and **]** change the size, **R** turns the material, **Shift+R** turns it back.
- **Alt** and dragging turns the view, the right mouse button too.
- The last button of the column turns on symmetry by X, Y and Z.

With a pen the pressure changes the size, the density or the angle; choose which in the brush editor.

## Layers

Drag layers to change their order. The eye hides a layer, the folder joins layers into a group, the right mouse button copies and removes. The channels above the view decide what the layer changes: for example only the roughness.

A material that covers the whole model can be painted away: take the **Mask** tool, and the layer gets a mask. In the **Mask** card choose **Worn edges** or **Dirt**, and the mask builds on the baked maps; the brush corrects it by hand.

## How a material lies

- **UV:** along the islands, with a number of repeats.
- **3 sides:** no seams between islands; the scale is a real length.
- **Camera:** as you see it now.

**Hide the repeats of the pattern** shifts and turns pieces of it so that they do not look alike.

## A curve

Click to set points and drag them. **Delete** removes a point, **Enter** lets the curve go. Click one of its points later to edit it again. **Fix in the layer** makes an ordinary stroke of it.

## Texture by description

The button **Texture by description** below the layers draws the model from your words. It needs ComfyUI with a model; the article “Models and AI” tells how to install it.

1. Describe the result in English, such as `rusty iron armor, worn edges`.
2. Press **Draw from all sides**. The pictures become a layer of their own, which you can erase, paint over and blend like any other.
3. Turn the model to a place that went wrong and press **Draw from here**. To replace what is there, turn on **Redraw what is there too**.

**Show where the views disagree** marks in orange where the pictures did not match, and in violet what none of them shows. Nearly every complex model has such places; correct them with the brush.

The neural network draws only colour, with shadows and highlights of its own invention. Set roughness and metal with other layers.

## Your own brushes

**Editor** in the **Brush** card opens the brush editor: the shape, spacing, scatter and pen pressure, with a field to try them. **Import** opens sets `.peltbrush` and pictures: a picture becomes the shape of a brush, bright where it paints. **Save to a file** writes a set for another computer.

## Good to know

- PeltIt keeps strokes, not pixels. If you change the UV or the size of the textures, the painting is drawn again at full quality.
- If you replace the Low-Poly with another shape, strokes stay where they were in space, so check them.
- Recipes hold no strokes: those belong to one model.
