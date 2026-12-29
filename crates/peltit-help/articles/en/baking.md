# Baking: maps from the High-Poly to the Low-Poly

Open a High-Poly and a Low-Poly and press **Bake**. If the Low-Poly has no UV, PeltIt unwraps it first. The maps are shown on the model and in the **Maps** panel.

**Draft** makes small maps very quickly. Start with it to check the rays and the seams.

## If the maps have errors

Open the **heat map** with the thermometer button above the 3D view. Red places hit nothing.

1. Press **Longer rays**: the reach doubles.
2. If one place stays red, take the **brush**. It moves the start of the rays only where you paint, and can straighten them.
3. If the rays hit parts nearby, choose **Same name** in the **Rays** section. Then handle_low sees only handle_high.

A draft starts by itself after each stroke. A stroke can be undone.

You can also open a **cage** of your own. It must have the same points and triangles as the Low-Poly.

## Maps

Choose the maps in the **Baking** card: normals, AO, curvature, cavity, thickness, ID, position and others. For Unreal choose the **DirectX** green channel, for Unity and Godot **OpenGL**.

- **Smoothing** of 2×2 or 4×4 removes steps along edges.
- **Bleed around islands** prevents visible seams when the engine shrinks the texture.
- **Objects and materials:** what is switched off takes no part in the bake.
- **Vertex colours:** one of the maps can also be written into the mesh itself.

## Ready textures

Add old maps in the **Ready textures** section, and PeltIt brings them to the new UV: from the old UV of the same model or from the High-Poly.

## Low-Poly and levels of detail

If there is no Low-Poly, **Make from the High-Poly** simplifies the model to the number of triangles you need. The **Levels of detail** card adds simpler copies of the Low-Poly. They use the same maps or get their own.

## Saving

**Save maps** writes PNG files to the folder you choose. Normals and other precise maps have 16 bits. PeltIt asks before it replaces files and never writes over the models and textures of the project.

## Many files

**Do many** opens the page **Batch**: the same settings are used for many models, and the High-Poly of the project serves all that have none of their own.
