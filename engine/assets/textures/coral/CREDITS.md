# Coral textures

## TerraFirmaCraft (EUPL-1.2)

Every `.png` here (`<colour>_coral.png`, `<colour>_coral_fan.png` and
`<colour>_coral_block.png`, for tube, brain, bubble, fire and horn) comes unchanged from
**TerraFirmaCraft**, which keeps its own coral textures under Minecraft's names
(`src/main/resources/assets/minecraft/textures/block/`) so that they replace Minecraft's.
They were added by TFC's developers (EERussianguy, commit `f8e0bb31`, "coral reefs",
December 2020), and the TFC repository is under the EUPL-1.2 unless otherwise noted
(nothing notes otherwise for these).

- https://github.com/TerraFirmaCraft/TerraFirmaCraft

`fetch_tfc_textures.sh` copies them here. Wall fans use the fan texture.

## Not here

- **Dead corals**: TFC draws them with Minecraft's own textures, which aren't open source.
  Worldgen places only living coral, so none are needed.
- **Sea pickles**: likewise Minecraft's, so TFC's reefs place none here (a departure: see
  `worldgen/src/coral.rs`).
- **Models**: TFC's coral blockstates name Minecraft's models. The plant is Minecraft's
  plain cross; the fan and wall fan shapes are our own (see `model` in
  `worldgen/gen/plants_gen.py`).
