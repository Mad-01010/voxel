# Water textures

## Still water: barce / vexio (MIT)

`water_still.png` and `water_still.png.mcmeta` come unchanged from **barce / vexio**'s
"Makes water a solid color!" resource pack (v1.4, `assets/minecraft/textures/block/`).

- https://modrinth.com/user/vexio
- https://youtube.com/@barce8008

Licensed under the **MIT licence** (as published; the pack itself ships no licence
file). It covers these files only, not the engine's code (EUPL-1.2).

Every pixel of every frame is one colour, a pale grey-blue (187, 200, 218) at 62%
opacity: the shader multiplies it by TFC's water colour map, as Minecraft and TFC
multiply water by the biome's or climate's water colour. 32 frames of 16x16, 2 ticks
(0.1 s) a frame, not blended (they're all the same).

## Flowing water: ours (EUPL-1.2)

`water_flow.png` and `water_flow.png.mcmeta` are made by `engine/gen/water_flow_gen.py`:
don't edit them by hand, change the script and rerun it. Faint pixel dashes along the
flow over the still water's colour, in Minecraft's layout (32 frames of 32x32, the
engine using each frame's top-left 16x16; each frame moves the pattern a pixel down;
1 tick a frame, so 1.25 blocks a second).
