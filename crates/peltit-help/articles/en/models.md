# Models: open, check, repair

Drop files on the window or press **Open models**. FBX, OBJ, glTF, GLB and STL work.

## High-Poly, Low-Poly and Cage

The place of a model comes from the name of its file: `_high` or `_hp`, `_low` or `_lp`, `_cage`. Without such a name the model with fewer triangles becomes the Low-Poly. The folder button puts another model in any place.

## The 3D view

- **Turn:** the right button, or Alt and the left one.
- **Move:** the middle button, or Shift and the right one.
- **Zoom:** the wheel, towards the pointer.
- **Show everything:** F.
- **Number of a polygon:** click the model.

The button at the top left changes the look: plain, normals, UV checker and facing. Outsides are blue, insides are red.

## Check

PeltIt looks for faults in every model by itself. Click a line and its triangles light up red, even behind the surface.

## Repair

**Repair** joins points, removes empty and doubled triangles, turns faces that are inside out and makes missing normals. You see the result first, then choose **Apply** or **Discard**. The file of the model is not changed.

## Units and axes

OBJ and STL do not say their units or which way is up. If the size is wrong, choose them in the card **Units and axes**.
