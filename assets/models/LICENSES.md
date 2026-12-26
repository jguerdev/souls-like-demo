# Character & Weapon Asset Licenses (`assets/models/`)

All 3D character models, armatures, skin weights, and embedded PBR textures in `assets/models/` are built exclusively from **CC0 1.0 Universal (Public Domain)** upstream assets and custom original sculpted armor/weapons authored for *Ashbound*.

## Exported Runtime Assets

| File | Description | License |
| :--- | :--- | :--- |
| `player.glb` | Light-Armored Paladin (~1.80 m tall, open-faced sallet helmet, visible anatomical human face & eyes, 5-fingered hands, 53-bone `game_engine` skeletal rig, silver-ivory & gold filigree plate armor, ivory tabard & cape, embedded PBR albedo/normal/ORM textures) | CC0 1.0 |
| `boss.glb` | *Vaelor, the Ashbound Warden* (~2.86 m tall, broad dark-iron giant, 53-bone `game_engine` skeletal rig, Gothic blackened-iron armor, articulated 5-fingered gauntlets, dread-helm with jagged iron crown & glowing visor eyes, tattered dark cloak, embedded PBR albedo/normal/ORM textures) | CC0 1.0 |
| `boss_phase3.glb` | *Vaelor, Ashbound Fury (Phase 3)* (~3.32 m tall, bare-chested heavily muscular sculpted colossus on the exact 53-bone `game_engine` skeletal rig, rich dark brown / Black skin with battle scars, subtle ash dusting, and high-contrast glowing molten ember veins/cracks, torn dark-iron belt/tassets, heavy gauntlets & greaves, dread-helm with jagged iron crown & intensified demonic visor eyes, embedded 1024px PBR albedo/normal/ORM/emissive textures) | CC0 1.0 |
| `paladin_axe.glb` | Medieval bearded Paladin battleaxe (seasoned hardwood haft, ribbed leather grip, gold collar/pommel/finial, beveled forged steel bearded blade & rear spike) | CC0 1.0 |
| `paladin_shield.glb` | Curved Paladin heater shield with raised gold cross emblem, boss umbo, gold perimeter rim, and rear leather straps | CC0 1.0 |
| `vaelor_greatsword.glb` | Massive blackened Gothic greatsword (~2.38 m) with swept barbed crossguard, hollow-ground beveled blade, and inlaid smoldering `VaelorEmberCore` fuller | CC0 1.0 |

## Upstream CC0 Sources

1. **MakeHuman / MPFB2 (`makehumancommunity/mpfb2` & `makehumancommunity/makehuman`)**
   - **Assets used:** `base.obj` anatomical human base mesh, male/muscular/proportions `.target.gz` morphs, `rig.game_engine.json` 53-bone humanoid armature & `weights.game_engine.json` skin weights, `mpfb_*.jpg` UV masks, and `brown_eye.png` iris texture.
   - **License:** [CC0 1.0 Universal (Public Domain)](http://www.makehumancommunity.org/content/license.html) — explicit CC0 license for MakeHuman base mesh, targets, rigs, weights, and core system assets.
   - **Source:** https://github.com/makehumancommunity/mpfb2 and https://github.com/makehumancommunity/makehuman

2. **Poly Haven (`rusty_metal_sheet` PBR texture set)**
   - **Assets used:** `Diffuse`, `nor_gl`, and `arm` maps composited with custom hammered-steel dimples, brushed grain, battle scratches, and ORM packing.
   - **License:** [CC0 1.0 Universal (Public Domain)](https://polyhaven.com/license)
   - **Source:** https://polyhaven.com/a/rusty_metal_sheet
