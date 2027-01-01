# PBR Tools

A desktop texture tool: packs and unpacks PBR channels (ORM, ORM + Specular in alpha, Base Color + Alpha and any other layouts), generates normal maps from height maps, keeps presets and recognizes files by their names. Operations live as separate modules — the list will grow.

Written in Rust, the UI is built with [Slint](https://slint.dev/). License: GPL-3.0-or-later (see [LICENSE](LICENSE)).

Documentation in other languages: [Русский](README.ru.md)

## Features

- **Role recognition by file name** — not tied to a single source: English and Russian variants, abbreviations (`AO`, `RGH`, `MTL`, `NRM`, `SPC`), camelCase and separators, fuzzy matching with typos, editable rules with weights and negative exclusions. Uncertain and unrecognized files are highlighted; the role can be set manually.
- **Channel layout presets**: built-in ORM, ORM + Specular (alpha), Base Color + Alpha; channels can be edited and your own presets saved.
- **Four equal channel cards R/G/B/A** (the window can be resized — columns reflow evenly): each card has its own square texture preview («+» opens a file dialog, the cross removes the texture) and its own options — source (empty / constant 0.0 / constant 1.0 / texture), expected role, what to take from the texture (red, green, blue, alpha, luminance) and inversion.
- **Auto-assignment of files**: the «Add files…» button (multi-select) or drag & drop from Explorer — the program distributes each texture into channels according to the recognized roles of the active preset (Quixel/Megascans, ambientCG, Poly Haven, textures.com, Unity Smoothness, etc.). Dropping a file onto a specific card assigns it to that channel. A single texture assigned to one of the RGB channels of a Base Color preset automatically fills the remaining channels with the same role.
- **Auto-inversion of Glossiness → Roughness** (and vice versa) when there is no separate roughness map.
- **Preset management**: create your own, rename by saving a copy, delete user presets (built-in ones are protected).
- **Unpacking**: the «Unpack texture» button takes the selected channel («Take from texture») from every cell with an assigned texture, respecting inversion, and writes a separate grayscale file `<name>_<Role>.<ext>` (Roughness, Metallic, AO, BaseColor, Specular…) into the output folder. The same packed texture can be placed into all four cells, each with its own role, channel and inversion.
- **Normal map generation from a height map** (the «Normal map» tab), single and batch:
  - a height map list with a thumbnail grid: thumbnails decode in the background and only for visible cards, each has a delete cross; files are added via the button or by dropping onto the window/list, duplicates are ignored;
  - during processing the preview shows the height map being processed, the cards show statuses (queued / processing / done / error), progress and the start button are at the bottom;
  - each map produces `<name>_Normal.png` next to it or in the common output folder;
  - gradient methods: central differences, Prewitt, Sobel, Scharr;
  - green channel format: OpenGL (Y up) and DirectX (Y down);
  - kernel size (radius 1–8, i.e. from 3×3 to 17×17) — wider and smoother;
  - pre-smoothing (0–8) — removes noise and banding steps;
  - «Smart smoothing (de-banding)» — like Photoshop's smart/surface blur: edges are found first (a luminance jump between neighbours greater than the threshold), then pixels are linked into regions across non-edges, and smoothing only happens inside its own region — averaging never crosses a detected edge. Enabled by a checkbox, next to it are sliders «Smoothing strength» (1–8, averaging radius) and «Edge threshold» (0.002–0.25 in height units, ~0.5–64/255: lower — more jumps count as edges, higher — they are smoothed as ordinary relief); all of it is stored in a preset;
  - strength (0.01× … limit, step 0.01), editable slider limit (0.5–50×, default 5×) — the value is applied on Enter or when leaving the field; invert height, write height into the alpha channel, normalize brightness (stretches the actual height range to 0…1 so the relief does not depend on how fully the source uses the scale);
  - a finished thumbnail in the grid is split diagonally: top-left is the source height, bottom-right is the normal map; clicking a finished thumbnail opens a viewer with a «Source ↔ Result» toggle;
  - the «Preview» button — a quick calculation on the central 512×512 crop of the first height map: three tabs «Source / After processing / Normal map» let you judge both preprocessing and the result;
  - **normal map presets**: built-in «Standard», «DirectX (Unreal)», «Soft relief», «Sharp edges» plus your own — save under a name, rename, delete (built-in ones are protected); a preset stores method, format, radius, smoothing, de-banding, strength, slider limit and flags;
  - input — 8- and 16-bit PNG/TGA/TIFF/BMP, output — PNG `<name>_Normal.png` into the output folder;
  - processing runs in a background thread (files one by one, each processed row-by-row in parallel via rayon), the UI stays responsive on large textures.
- **Hover feedback**: buttons, tabs, the slider, crosses, channel cards and finished thumbnails highlight on hover (pointer cursor).
- **Output folder**: next to the first assigned texture by default, you can choose your own and reset back (for normal maps — next to the height map).
- **Open result**: the result path in the bottom panel is a link (clicking opens the file in the associated editor); next to it are «Open» and «Open folder» buttons (the folder opens with the file selected). The same buttons are in the image viewer header.
- **Application icon** in the window and in Explorer (exe resource).
- **Formats**: read PNG, JPEG, TGA, TIFF, BMP, WebP; write PNG, TGA, TIFF (8 bits per channel).
- **Settings** (rules, user presets, output folder, normal map parameters) are stored in `%APPDATA%/PBR Tools` as JSON.
- **Settings** (the «Settings» button in the top-right corner of the window): interface language selection (Русский / English) with instant switching, the default output folder, opening the settings folder.

## Architecture

The UI is separated from the logic so it can be replaced (Slint, egui, Tauri, CLI) without rewriting the core:

| Crate | Purpose | UI-dependent |
|---|---|---|
| `crates/pbr-core` | texture roles, recognition, presets, per-pixel channel assembly, normal map generation (`normal_map`) | no |
| `crates/pbr-app` | application state, build plan, execution, settings storage | no |
| `crates/pbr-ui-slint` | thin adapter: the Slint window and wiring actions to `pbr-app` | yes |

A new interface is a new adapter crate that holds `AppState` and calls its methods.

## Languages

Documentation: [English](README.en.md) · [Русский](README.ru.md)

## Building and running

Requires Rust (edition 2024, tested on 1.100).

```sh
cargo run -p pbr-ui-slint --release
cargo test --workspace
```

## Roadmap

- GPU acceleration of heavy operations (wgpu) and result preview for 8K+ textures;
- a «Combine» item in the Windows Explorer context menu (IExplorerCommand + sparse MSIX package);
- 16-bit and EXR maps;
- a recognition rule editor right in the UI.

## Branches

- `main` — stable state;
- `feat/*` — ongoing work.
