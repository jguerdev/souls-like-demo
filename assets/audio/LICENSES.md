# Voice & Audio Asset Licenses (`assets/audio/`)

Sound effects in `sfx/` are recordings released as CC0; see [Sound effects](#sound-effects-assetsaudiosfx).

All human combat vocalizations and cutscene dialogue audio files in `assets/audio/voice/` are sourced from **CC0 1.0 Universal (Public Domain)** real human vocal recordings and bespoke dialogue voice audio produced for *Ashbound*.

## Shipped Runtime Voice Assets (`assets/audio/voice/`)

| Files | Description | Source & License |
| :--- | :--- | :--- |
| `grunt_1.wav` – `grunt_4.wav` | Real human male combat exertion grunts (Phases 1 & 2 light/medium swings), formant-preserving bass-baritone deepened (`-2.4` st) with warm chest-resonance EQ and tight onset trim | **Male Grunt/Yelling Sounds** by *Haeldb* (OpenGameArt) — [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) |
| `scream_1.wav` – `scream_4.wav` | Real human male fierce battle yells/screams (Phases 1 & 2 heavy strikes & lunges), formant-preserving bass-baritone deepened (`-2.4` st) with warm chest-resonance EQ | **Male Grunt/Yelling Sounds** by *Haeldb* (OpenGameArt) — [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) |
| `charge_roar.wav` | Sustained real human male battle roar (unblockable flame-charge specials & Phase 2 awakening), formant-preserving bass-baritone deepened (`-2.4` st) | **Male Grunt/Yelling Sounds** by *Haeldb* (OpenGameArt) — [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) |
| `pain_1.wav`, `pain_2.wav` | Real human male pain groans & gasps (parry stagger, poise-break, Riposte impale), formant-preserving bass-baritone deepened (`-2.4` st) | **Grunts - Male Death and Pain** by *TheBardOfBlasphemy* (OpenGameArt) — [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) |
| `death.wav` | Real human male defeated death vocalization (`ActionState::Dead`), formant-preserving bass-baritone deepened (`-2.4` st) | **Grunts - Male Death and Pain** by *TheBardOfBlasphemy* (OpenGameArt) — [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) |
| `phase3_roar.wav`, `phase3_scream_1.wav` – `phase3_scream_3.wav`, `phase3_grunt_1.wav`, `phase3_grunt_2.wav` | Violent demonic-human Phase 3 vocal evolution: raw real human male screams layered with a deep pitch-shifted sub-voice double, formant-preserving bass-baritone deepening (`-1.9` st), warm chest-resonance EQ, peak overdrive grit, flame undertone, and dark cathedral reverb | Derived from **Male Grunt/Yelling Sounds** by *Haeldb* (OpenGameArt) — [CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/) |
| `cutscene_line.wav` | Spoken Phase 3 transformation cutscene line: *"You made me do this. I need your foams."* — slower, methodical, commanding bass-baritone human male voice (`en-US-ChristopherNeural` with formant-preserving `-2.3` st deepening, deliberate dramatic mid-line pause, warm chest-resonance EQ, and subtle stone-cathedral early reflections, ~4.4 s) | Original dialogue asset generated for *Ashbound* |
| `prayer_1.wav` – `prayer_6.wav` | Six solemn spoken Paladin prayer lines (*"Our father in heaven"*, *"Hallowed be thy name"*, *"May your kingdom come"*, *"Lead us not into temptation"*, *"Deliver us from the evil one"*, *"May your will be done"*) — noble male voice (`Piper en_GB-alan-medium` with warm sanctuary EQ, subtle stone early reflections, and tight <=10 ms onset trim, 44.1 kHz mono 16-bit PCM) | Original voice assets generated for *Ashbound* using open-source Piper neural TTS |

## Upstream CC0 Sources

1. **Haeldb — Male Grunt/Yelling Sounds**
   - **URL:** https://opengameart.org/content/male-gruntyelling-sounds
   - **Archive:** `https://opengameart.org/sites/default/files/yelling%20sounds.zip`
   - **License:** CC0 1.0 Universal (Public Domain)

2. **TheBardOfBlasphemy — Grunts - Male Death and Pain**
   - **URL:** https://opengameart.org/content/grunts-male-death-and-pain
   - **File:** `https://opengameart.org/sites/default/files/death%20pain%20grunts.wav`
   - **License:** CC0 1.0 Universal (Public Domain)

## Sound effects (`assets/audio/sfx/`)

`scripts/build_sounds.py` downloads these recordings, layers and trims them, and writes the WAV files
(44.1 kHz, mono, 16-bit). All of them are [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/),
checked on each source page. The mixes are CC0 as well.

| Pack on OpenGameArt | Author | Used for |
| :--- | :--- | :--- |
| [Fantasy Weapons and Apparel SFX Library](https://opengameart.org/content/fantasy-weapons-and-apparel-sfx-library) | Vehicle (Jan Schupke) | Sword clashes and scrapes, boots, buckles, and the healing tone |
| [Swish - bamboo stick weapon swhoshes](https://opengameart.org/content/swish-bamboo-stick-weapon-swhoshes) | qubodup | Weapon swings |
| [33 metal clang sounds from cast iron pans](https://opengameart.org/content/33-metal-clang-sounds-cast-iron-pans) | bart | Weight of armor hits and parries |
| [RPG Sound Pack](https://opengameart.org/content/rpg-sound-pack) | artisticdude | Mail, light armor, and cloth |
| [80 CC0 RPG SFX](https://opengameart.org/content/80-cc0-rpg-sfx) | rubberduck | Blades, metal, stones, and fire bursts |
| [75 CC0 breaking / falling / hit sfx](https://opengameart.org/content/75-cc0-breaking-falling-hit-sfx) | rubberduck | Breaking rock and falling metal |
| [Fantozzi's Footsteps](https://opengameart.org/content/fantozzis-footsteps-grasssand-stone) | Fantozzi | Footsteps on stone |
| [8 wet squish, slurp impacts](https://opengameart.org/content/8-wet-squish-slurp-impacts) | Independent.nu | Wounds |
| [10 Impact/Shield Blocks](https://opengameart.org/content/10-impactshield-blocks) | StarNinjas | Body impacts |
| [Thwack Sounds](https://opengameart.org/content/thwack-sounds) | AntumDeluge | Body impacts and Vaelor's steps |
| [Muffled Distant Explosion](https://opengameart.org/content/muffled-distant-explosion) | NenadSimic | Low end of heavy impacts |
| [Cave In](https://opengameart.org/content/cave-in) | StarNinjas | Shattering ground |
| [Flare ignition](https://opengameart.org/content/flare-ignition) | qubodup | Sword igniting (a sped-up match) |
| [Fireplace Sound loop](https://opengameart.org/content/fireplace-sound-loop) | PagDev | Brazier fires |
| [Storm Arwen 2022](https://opengameart.org/content/storm-arwen-2022) | Tsorthan Grove | Wind |
