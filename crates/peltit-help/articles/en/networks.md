# Models and AI

The neural networks run on your computer, and pictures are sent nowhere. They are not part of the program. The page **Models and AI** shows the size, licence and source of each; a download begins only when you press its button, and the file is checked against its checksum.

## Make a texture larger

1. Download a model: the light one for speed, or the large one for detail.
2. Press **Enlarge a texture…** and choose a file.
3. Choose how many times, compare with the line between before and after, and save.

For a normal map, say that it holds normals: their directions stay right. For a texture that repeats, say that it is seamless.

The node **Enlarge** of the pipeline does the same to the maps before the export.

## Clean maps from few rays

Download Intel Open Image Denoise and turn on **Take noise out with a neural network** in the settings of the bake. AO, Thickness and other soft maps become clean even with few rays. Normals are not changed.

## If it does not work

- **It does not download:** check the network and the free space, then press the button again.
- **The graphics card failed:** the work goes on on the processor, which takes longer.
- **A model that crashes** does not close PeltIt: it runs in a process of its own.
