# Bamboo textures

## TerraFirmaCraft (EUPL-1.2)

`stalk.png`, `small_leaves.png` and `large_leaves.png` come unchanged from
**TerraFirmaCraft**, which keeps its own bamboo textures under Minecraft's names
(`src/main/resources/assets/minecraft/textures/block/bamboo_<name>.png`) so that they replace
Minecraft's. The TFC repository is under the EUPL-1.2 unless otherwise noted (nothing notes
otherwise for these).

- https://github.com/TerraFirmaCraft/TerraFirmaCraft

`fetch_tfc_textures.sh` copies them here. Golden bamboo's stalk is TFC's too, in
`plant/golden_bamboo`; its leaves are these.

## Not here

- **Models**: Minecraft's leaves are a plain cross, written in `worldgen/gen/plants_gen.py` (see
  `model`), and the green stalk borrows the shape of TFC's golden one.
