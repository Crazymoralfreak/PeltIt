# UV: seams, islands, packing

Open a Low-Poly and press **Unwrap**. PeltIt finds the seams, lays the islands flat and packs them. If the file already has a UV, **Take the UV of the file** uses that one. The file of the model does not change.

## Seams

The seam button above the 3D view shows the seams. While it is on:

- **Click an edge:** make a seam or take it away.
- **Shift and click:** the whole way from the last edge.
- **Double click:** the whole line of edges.

After the first change the seams are yours. If a piece does not lie flat, PeltIt adds a cut and tells you.

## Islands

- **Pick:** click, Shift and click, or draw a frame. All: Ctrl+A.
- **Move:** drag. Shift holds the direction, Ctrl moves along the grid, the arrow keys move by a pixel.
- **Turn and resize:** the handles around the island. With Ctrl it turns by 15°.
- **Straighten:** R. **Turn by 90°:** T. **Mirror:** M.
- **Pack again:** P. Moves made by hand are dropped.
- **Hide:** H, show all: Shift+H.
- **Move the map:** middle or right button. **Zoom:** wheel. **Show everything:** F.

A right click opens a menu that can cut an island along an edge and weld a seam. Islands that lie on each other are red.

## Stretch

The thermometer button colours the islands: blue lies as on the model, red is twice too large or too small. To make it better, add a seam.

## The map

The **UV layout** card sets the size of the map, the padding between islands, the number of UDIM tiles and your own density in pixels per centimetre. **Add to the same map** under the Low-Poly makes an atlas of several models.

## Export

**Export mesh** writes the Low-Poly with its new UV as GLB or OBJ. The triangles stay the same. OBJ does not keep the skeleton, shape keys or vertex colours, so choose GLB for those.
