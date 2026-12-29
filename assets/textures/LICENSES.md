# Texture Licenses (`assets/textures/`)

Every texture here comes from [Poly Haven](https://polyhaven.com) and is
**CC0 1.0 Universal (public domain)**: <https://polyhaven.com/license>. CC0 allows redistribution
and needs no attribution; sources are listed so the files can be rebuilt.

| Folder | Used for | Source |
| :--- | :--- | :--- |
| `floor/` | Arena cobblestones | [cobblestone_floor_08](https://polyhaven.com/a/cobblestone_floor_08) |
| `pillars/` | Pillars, arches, and walls | [mossy_stone_wall](https://polyhaven.com/a/mossy_stone_wall) |
| `dark_stone/` | Plinths, coping, statues, tombs, distant ruins | [seaside_rock](https://polyhaven.com/a/seaside_rock) |
| `metal/` | Braziers, pillar bands, and railings | [rust_coarse_01](https://polyhaven.com/a/rust_coarse_01) |
| `cloth/` | Cape, tabard, and Vaelor's cloak (dye removed, soft stains added) | [rough_linen](https://polyhaven.com/a/rough_linen) |
| `leather/` | Belts, straps, and weapon grips | [brown_leather](https://polyhaven.com/a/brown_leather) |
| `wood/` | Axe haft | [fine_grained_wood](https://polyhaven.com/a/fine_grained_wood) |
| `foliage/` | Grass, fern, and ivy atlas, composed in `scripts/texture_composites.py` | [grass_medium_02](https://polyhaven.com/a/grass_medium_02), [fern_02](https://polyhaven.com/a/fern_02), [nettle_plant](https://polyhaven.com/a/nettle_plant) |
| `banner/` | Sanctuary banners: the linen scan plus an original sigil, stains, and tears made in `scripts/texture_composites.py` | [rough_linen](https://polyhaven.com/a/rough_linen) |
| `fort_wall/`, `fort_trim/` | Perimeter walls, towers, and walkway walls | [modular_fort_01](https://polyhaven.com/a/modular_fort_01) |
| `cliff/` | Cliffs and mountains | [namaqualand_cliff_02](https://polyhaven.com/a/namaqualand_cliff_02) |
| `rock/` | Rubble | [rock_moss_set_01](https://polyhaven.com/a/rock_moss_set_01) |
| `statue/` | Statues behind the apse | [gothic_statue](https://polyhaven.com/a/gothic_statue) |

## Rebuilding

```bash
python3 scripts/fetch_assets.py       # downloads the sources into target/asset_sources/
python3 scripts/fetch_assets.py --models  # model sources, for fort_*, cliff, rock, and statue
pip install numpy pillow zstandard etcpak
python3 scripts/optimize_textures.py  # packs them; pass folder names to rebuild only those
```

Color maps are BC7 sRGB, normal maps are BC5 (OpenGL convention, Z rebuilt in the shader), and `arm`
maps are linear BC7 with occlusion in red, roughness in green, and metallic in blue.
