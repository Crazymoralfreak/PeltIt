# Models and AI

The neural networks run on your computer, and pictures are sent nowhere. There is one exception: if you give the address of a ComfyUI on another computer yourself and allow it. They are not part of the program. The page **Models and AI** shows the size, licence and source of each; a download begins only when you press its button, and the file is checked against its checksum.

## Make a texture larger

1. Download a model: the light one for speed, or the large one for detail.
2. Press **Enlarge a texture…** and choose a file.
3. Choose how many times, compare with the line between before and after, and save.

For a normal map, say that it holds normals: their directions stay right. For a texture that repeats, say that it is seamless.

The node **Enlarge** of the pipeline does the same to the maps before the export.

## Clean maps from few rays

Download Intel Open Image Denoise and turn on **Take noise out with a neural network** in the settings of the bake. AO, Thickness and other soft maps become clean even with few rays. Normals are not changed.

## Textures by description

They need ComfyUI, a model and the shape network that goes with it.

- **You have ComfyUI:** PeltIt finds it by itself, running or not. If it does not, open **Where ComfyUI is** and give its address or folder.
- **You have none:** on Windows it can be downloaded here, for your graphics card. It is a separate program under GPL-3.0. PeltIt starts it, and stops it when PeltIt closes.
- **The model:** SDXL draws more detail; SD 1.5 is lighter for the graphics card but understands words less well. Each needs its own shape network.

Models downloaded here are seen only by the ComfyUI that PeltIt has started.

## Download folder

**Choose a folder…** at the top of the page changes where new downloads go. What was downloaded before stays where it is and keeps working. You can choose a shared folder with models of ComfyUI or PixelIt: PeltIt uses the files that are already there and does not delete them.

## If it does not work

- **It does not download:** check the network and the free space, then press the button again.
- **The graphics card failed:** the work goes on on the processor, which takes longer.
- **Drawing ran out of graphics memory:** choose **Fast** or SD 1.5.
- **A model that crashes** does not close PeltIt: it runs in a process of its own.
