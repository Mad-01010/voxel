# Volcano, kaolin and deposit textures

The textures in this folder that came with the volcanoes, the kaolin and the ore deposits. (Water's and coral's have their
own credits, in `water/` and `coral/`.)

## Ours (EUPL-1.2)

TerraFirmaCraft draws these with Minecraft's textures, which aren't open source, so both are
made from scratch by a script. Change the script and rerun it, never the image.

- `lava.png`: `engine/gen/lava_gen.py`. 32 frames of 16x16, top to bottom, that loop.
- `obsidian.png`: `engine/gen/obsidian_gen.py`. The obsidian shards' texture.
- `destroy.png`: `engine/gen/destroy_gen.py`. The ten crack pictures drawn over a block as it breaks,
  16x16 each, one above the next (Minecraft's `destroy_stage_*` aren't open source).

## TerraFirmaCraft (EUPL-1.2)

Copied unchanged by `fetch_tfc_textures.sh`:

- `rock/magma/<rock>.png`: the seven igneous rocks' magma, three frames each (only the first
  is drawn).
- `groundcover/pumice.png`: TFC's item texture, which its block uses too.
- `ore/sapphire.png`, `ore/topaz.png`.
- `kaolin/*.png`: kaolin clay, and what's under its grass.
- `deposit/*.png`: the specks of metal drawn over gravel.

https://github.com/TerraFirmaCraft/TerraFirmaCraft
