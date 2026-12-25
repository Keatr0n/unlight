# unlight

a clone of lightroom classic entirely vibed with claude. Tbh this was more of an experiment than anything, but it seems to work, so I can't really complain.

## Running

if you got nix then just

```shell
nix run .
```

It also can be run without all the local ai stuff with

```shell
nix build .#without-ai
```

You also get `unlight-cli`, which does most of it without a window. `info`, `render`, `export`, `merge`, `bench` and `compare-preview` are the good ones.

---

If you're not on nix, you'll need Vulkan, LibRaw, lensfun, lcms2, libjxl and libavif, plus whatever else is in `flake.nix`, then

```shell
cargo run --release -p unlight-app --bin unlight
```

I've never actually tried it outside of nix tho, so good luck.

No GPU? It'll run on Mesa's llvmpipe if you point `VK_DRIVER_FILES` at lavapipe's ICD file. It works, but it's not what you'd call fast.

## What's in it

**Library:** folders, collections, smart collections, keywords, ratings, flags, colour labels, filters, grid, loupe, compare and survey views, import, XMP sidecars and virtual copies. Edited photos show their edit everywhere (crop, masks and all), even while it's still being dragged or waiting to be saved, with small badges for edits and crops.

Organising:

- Drag photos from the grid or filmstrip onto a collection to add them, or onto a keyword to tag them. The pointer carries a count of what you're holding, and the target lights up.
- Collection sets nest collections and other sets. Drag a collection onto a set to move it. Collections show their counts, and can be renamed, duplicated (smart ones too) or made the `b` target.
- `b` adds the selection to the Quick Collection, or to the collection you've made the target, and takes it out again if it's all there already.
- The Catalog section has All Photographs, Quick Collection, Last Import, Recently Edited (the last week), Unflagged, No Keywords and Missing Photos, each with a count.
- Folders are a tree you can fold, with counts that include subfolders. Right-click one to show it in your file manager.
- Stacks group bursts under one cover. `ctrl+g` stacks the selection, `ctrl+shift+g` unstacks, `s` folds or opens the stack in the Library, and the right-click menu can set the cover, stack by capture time (3 seconds apart) or stack virtual copies with their master. Rating or flagging a folded stack changes its cover only.
- Auto-advance (the button under the grid) moves on after a rating or flag. Holding `shift` with a rating or flag key does it once.
- Photo, Delete Rejected Photos removes rejects from the catalog. Ticking the box also moves the files and their sidecars to the desktop trash. It never deletes for good, and a file it can't trash (on another drive, say) stays where it is.
- The filter bar combines colour labels, has a no-label swatch, tests ratings as at least, exactly or at most, filters on edited or unedited, and says how many controls are active with a Clear button.
- Keywords have a list with counts, drag targets, rename, merge and delete. The keyword box suggests as you type. With several photos selected, a keyword only some of them have shows as `2/5`.
- Upgrading an older catalog first copies it to `catalog.sqlite.v<old>.bak` beside it.

**Develop:**

- White balance, the usual Basic sliders, Auto tone, parametric and point curves, HSL, black and white, colour grading and calibration
- Sharpening, noise reduction, Texture, Clarity and Dehaze
- Lens profiles, chromatic aberration, defringe, perspective, Upright and Guided Upright
- Crop and straighten, rotate and flip, post-crop vignette and grain
- Brush, linear, radial, luminance range and colour range masks
- Healing, clone and red-eye
- History, snapshots, presets, copy and sync settings, before and after
- Soft proofing with printer ICC profiles and a gamut warning

**Photo Merge:** HDR and panorama. You get a linear `.ulr` file that develops like a normal raw, so you can still push it around afterwards.

**Export:** JPEG, TIFF, PNG, JPEG XL and AVIF, or the raw file with an XMP sidecar, in batches. The dialog (Ctrl+Shift+E) has presets down the left and settings in sections on the right: location (a chosen folder, beside the original, recent folders, a subfolder made from tokens), file naming (a template with clickable tokens and a live example, a start number, custom text), per-format settings, sizing by long or short edge, width and height, megapixels or percentage, output sharpening, metadata, and a text or image watermark with a preview. It shows the size a photo will come out at and about how big the file will be, and warns about enlarging, a folder it can't write to, too little disk space and file names that collide. A JPEG can be held under a size limit.

Your settings, recent folders and your own presets are remembered between runs. Tick more than one preset to export several versions in one go. Ctrl+Alt+Shift+E exports with the last settings without asking, and the File menu and the right-click menus of the grid, filmstrip and Develop have Export and a submenu of presets. Exports run in the background: the top bar shows the count, the time left and a cancel button, more exports queue behind the one running, and when one finishes you can open its folder or try the failures again. Pending edits are written to the catalog before an export starts, so it always uses what's on screen. An export never writes into the folder your originals are in (unless you ask for "beside the original", and then it won't overwrite your camera's files or anything in the catalog, even when the drive ignores upper and lower case). The raw copy gets a sidecar made from that photo or virtual copy's own settings, with anything another program put in your existing sidecar carried over; the original sidecar isn't touched. `unlight-cli export --preset` also knows your own presets.

## Shortcuts

They're mostly the Lightroom ones, so your fingers should already know them.

`g`: **g**rid

`e`: loupe

`d`: **d**evelop

`p` / `x` / `u`: **p**ick, reject, **u**nflag

`delete`: remove from the catalog (the file stays on disk, and it asks first)

`b`: add to the Quick Collection

`ctrl+g` / `ctrl+shift+g`: stack / unstack (`s` folds a stack)

`shift` with `0` to `5`, `p`, `x` or `u`: set it and go to the next photo

`0` to `5`: rating

`6` to `9`: colour label

`r`: crop

`q`: heal

`m`: **m**asks (`o` shows the mask overlay)

`j`: clipping warning

`s`: **s**oft proof (`shift+s` for the gamut warning)

`ctrl+[` / `ctrl+]`: rotate left / right (flips are in the Photo and right-click menus)

`ctrl+u`: Auto tone

`ctrl+h` / `ctrl+m`: merge to **H**DR / pano

`?`: the full list of shortcuts and gestures (also in the Help menu)

### Mouse

`alt` + drag a slider: show where it acts instead of the photo, for as long as you hold it. Exposure, Whites and Blacks show clipping, Sharpening shows luminance, halos or its mask, everything else shows the area it changes in white. White balance, geometry and lens distortion have no view

`shift` + drag a slider (or the wheel, a curve point, a colour wheel): fine adjustment

Double-click a slider to reset it. The wheel only steps a slider while the pointer is over its track, anywhere else it scrolls the panel

Drag the histogram to change Blacks, Shadows, Exposure, Highlights or Whites, whichever zone you're over. `shift` is fine, `alt` shows the area, double-click resets

## Cameras

Anything LibRaw 0.22 can decode should load, but these are the ones that have been tested on real files

| Camera | Notes |
|---|---|
| Sony ARW | Corrections come from the makernotes |
| Canon CR3, CR2 | cRAW works too |
| Nikon NEF | HE and HE* can't be decoded. You get the embedded preview and a clear error, never garbage |
| Fujifilm RAF | Proper X-Trans demosaic |
| Pixel DNG | GainMap and warp opcodes get applied |
| Panasonic RW2 | Distortion is corrected by default, because Micro Four Thirds lenses kinda rely on it |

## Camera profiles

Adobe's profiles can't be shipped with this for obvious reasons, but if you've got any `.dcp` files just throw them in `~/.local/share/unlight/profiles`, hit Rescan Profiles in the Profile menu in Basic and pick one. No restart needed. Without one you get Unlight's own default look, which was fitted against camera JPEGs.

## AI

Claude thought it'd be neat to have some ai stuff in here as well, so included in the default build is Select Subject, Select Sky and AI Denoise running on ONNX Runtime, and the models only get downloaded when you ask for them.

It's CPU only because a long GPU job can trip amdgpu's 2 second timeout and take your desktop with it, and I'd rather not.

AI Denoise is in the Detail panel next to Noise Reduction, and in the Photo menu and the right-click menu, which also handle a whole selection ("Denoise 5 Photos"). It shows a sample from the middle of the photo before and after (press and hold to see the original), a time estimate measured on your machine, and then runs in the background while you keep editing. The result is a new `<name>-Denoised.ulr` beside the original, the same kind of file Photo Merge makes, with the original's edits carried over and noise reduction set to zero. Fast is a 124 MB model, Best is the 468 MB one that keeps a little more fine detail and is several times slower. On my machine a 24 MP photo takes about 70 seconds with Fast and 5 minutes with Best, or nearer 8 if the laptop is already hot.

`UNLIGHT_AI_THREADS` and `UNLIGHT_AI_LANES` override how many threads and how many sessions side by side the models use, which is handy for timing settings against each other. `unlight-cli ai denoise photo.ARW -o out.png` times a whole photo with Fast, and `--best` does the same with Best.

The licensing rabbit hole for each model is in [MODELS.md](crates/unlight-ai/MODELS.md). The short version is BiRefNet got left out because its training data bans commercial use.

## Is it fast too

This is on my framework with a Ryzen AI 9 HX 370 and Radeon 890M igpu. The slider numbers are after 5 minutes of heat soak.

| Thing | Time |
|---|---|
| Dragging a slider on a 61 MP photo (GPU, p95) | 4.2 ms |
| Same but with every tool switched on | 9.9 ms |
| Adding 16 masks on top | +1.25 ms |
| Exporting a 61 MP photo, from the command line | 1.0 s |
| Exporting a 100 MP photo, same | 2.4 s |
| Next photo, once it's preloaded | about 7 ms |
| Next photo after a 0.3 s pause (p95) | 9 ms, was 117 ms |
| Holding the arrow key, until it's editable | 33 ms, was 148 ms (p95 100 ms, was 455 ms) |
| Batch exporting 10 photos from 10 cameras (12 to 100 MP), full size | 4.4 s, was 13.8 s |
| Same but as web JPEGs | 5.6 s, was 13.9 s |

The 1000 photo batch took 24 min with no GPU resets on the old exporter. It hasn't been run again on the new one.

Those are GPU times, I haven't measured slider to actual screen on a real display yet. But it feels quick enough.

## What's still not great (claudes opinion)

- The default look isn't quite there. It's meant to land near the camera's own JPEG and it's still further off than I'd like, and the Canon M6 II comes out too bright.
- Panoramas cap out at 16384 px because a photo has to fit in one texture, so ten 61 MP frames come out at 25% scale.
- Photo Merge has only been tested on synthetic sets made from real raws, plus some real 8-bit photos. It hasn't seen an actual raw bracket or raw pano yet.
- Healing uses round spots, so you won't be removing any cars.
- Auto tone is pretty conservative. It fixes badly exposed photos but barely touches good ones.
- With heavy sharpening or noise reduction turned off, the preview can sit slightly off the export.
- No HDR or wide gamut display output, it's all sRGB on screen.
- Hair in Select Subject is unproven, because nobody has run it on a portrait yet.
- It matches what Lightroom's controls do, not its exact pixels. Adobe's process isn't public, so that's as close as it gets.

## Working on it

```shell
nix develop
nix flake check
```

The flake check needs no sample files and runs the GPU tests on llvmpipe. Heads up that nix only sees tracked files, so if you add a shader and forget to `git add` it, `cargo build` will work and `nix build` won't.

Tests that need real raws skip themselves unless `UNLIGHT_SAMPLES` points at the files from `scripts/fetch-samples.sh`. There are also two slow ones you have to ask for, ideally on a quiet machine

```shell
export UNLIGHT_SAMPLES=~/.cache/unlight-samples
cargo test --release -p unlight-app --test latency -- --ignored --nocapture
cargo test --release -p unlight-app --test soak -- --ignored --nocapture
```

`unlight-cli hang-test` hangs the GPU on purpose to test recovery. It can take your whole desktop session down with it, so it makes you pass a flag saying you understand that. I still haven't run it, the normal tests just simulate losing the device.

If you change how an existing recipe renders, bump `PROCESS_VERSION` in `unlight-recipe` so old edits keep looking the same.

```
crates/
  unlight-raw-sys/      LibRaw bindings
  unlight-raw/          decoding, metadata, DNG opcodes, the .ulr format
  unlight-recipe/       versioned edit recipes
  unlight-color/        matrices, DCP, proofing colour
  unlight-lens/         lens profile resolution
  unlight-lensfun-sys/  lensfun bindings
  unlight-engine/       wgpu passes, scheduler, shaders
  unlight-merge/        HDR and panorama, CPU only
  unlight-output/       file writers, ICC, metadata
  unlight-deliver/      batch export, several photos in flight
  unlight-catalog/      SQLite catalog, thumbnails, XMP
  unlight-ai/           optional local models
  unlight-cli/          headless tools and benchmarks
  unlight-app/          the UI, and the only crate that touches egui
```

## Licence

GPL-3.0. The Inter font is under the SIL Open Font License.
