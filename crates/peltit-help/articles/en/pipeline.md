# Pipeline, batch and recipes

Everything you do with an asset is a step of a pipeline. The pages “Asset” and **Pipeline** show the same project: change the bake on one, and it changes on the other.

## Nodes

- Drag a step from the left onto the canvas or press **Add a node**. A new step is joined to the chosen one.
- Pull from port to port to join them. Let go over an empty place, and the list shows only the steps that fit.
- A circle is a mesh, a diamond is maps, a square is an asset with materials.
- Click a node to change its settings at the right.

| Key | What it does |
|---|---|
| F | Show everything |
| Delete | Delete what is chosen |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut, paste |
| Ctrl+D | Duplicate |
| Ctrl+A | Choose everything |
| Ctrl+G | Put a frame with a note around |
| B | Stop before the step |
| Shift and a click | Add to the choice |
| Shift and a drag | Choose with a frame |

## Checks, retries and folders

- **Check** sends the asset one of two ways, for example “No UV”. **Merge** brings the ways together again.
- **Bake again** bakes with longer rays as long as too many pixels are empty.
- **Models folder** repeats all steps after it for every asset of a folder.

## Running

**Run** does the steps in order. The node at work glows, and the trace at the right grows with times and results. What has not changed is taken as it is.

A chosen node has **Run from here** and **Run up to this step**. Before a stop the run waits until you press **Go on**.

PeltIt does not replace files of others until you turn on **Replace files with the same names**.

## Batch

The page **Batch** does the same steps for many models. Add files or a folder: pairs are found by name, for example `sword_high` and `sword_low`. A fault in one asset does not stop the others.

The **Watched folder** does a model as soon as it is saved, while PeltIt is open. Finished files are replaced.

## Recipes

A recipe keeps the steps without your models and folders. **Save as a recipe** keeps the pipeline, **Use on the asset** puts the steps of the recipe in place of those of the project; the models stay. A recipe is a `.peltrecipe` file that can be given to others: drop it on the window.

Substance materials `.sbsar` are not computed anew in a pipeline: it uses the maps you already have in the library.
