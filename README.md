<h1 align="center">Rasterloom</h1>

<p align="center"><strong>A desktop WGSL sandbox with a node graph, live editor, and GPU preview.</strong></p>

<p align="center">
  <a href="#quick-start">Run locally</a> ·
  <a href="#quick-try-gallery">Try a preset</a> ·
  <a href="#writing-a-shader">Write a shader</a> ·
  <a href="#controls">Controls</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

[![Illustration of the Rasterloom workspace showing a compute graph, WGSL editor, and noise preview](assets/gallery/compute_noise-gpui.jpg)](#quick-try-gallery)

## Quick start

Install stable Rust with [rustup](https://rustup.rs). Rasterloom uses Metal on macOS, Vulkan or DX12 on Windows, and Vulkan on Linux. On macOS, install the Xcode Command Line Tools (`xcode-select --install`) for GPUI’s Metal shaders.

```sh
git clone https://github.com/am-miracle/rasterloom.git
cd rasterloom
cargo run --release --locked
```

Open **Preset → Animated Plasma** and drag **speed** on the **Plasma Controls** card. Select **Plasma Generator** to edit the WGSL and watch the preview update.

`cargo run` also works for development. Dependencies are optimized in debug builds to keep the preview responsive.

## Quick-try gallery

Choose a graph from **Preset** in the toolbar. To open a copy from your checkout, use **File → Open…** and select its JSON file.

| Preview | Try it in Rasterloom |
| --- | --- |
| <img src="assets/gallery/animated-plasma.webp" width="288" alt="Overlapping rainbow waves"> | **Animated Plasma**<br>One fragment shader draws moving waves. Drag `scale` on **Plasma Controls** to change their spacing.<br>[Animated Plasma JSON](assets/presets/01_animated_plasma.json) |
| <img src="assets/gallery/blur-chain.webp" width="288" alt="Glowing cyan rings with softened edges"> | **Multi-Pass Blur Chain**<br>A second shader blurs the first pass. Take `radius` on **Blur Radius** from `0` to `16` to soften the rings.<br>[Multi-Pass Blur Chain JSON](assets/presets/02_blur_chain.json) |
| <img src="assets/gallery/compute-noise.webp" width="288" alt="Grid of blue and gold noise cells"> | **Compute Noise Field**<br>A compute kernel fills a 256 × 256 buffer that feeds **Output**. Raise `frequency` on **Field Controls** to make the cells smaller.<br>[Compute Noise Field JSON](assets/presets/03_compute_noise.json) |

## What you can build

| Workflow | What Rasterloom gives you |
| --- | --- |
| [Live shader editing](#writing-a-shader) | Inline WGSL diagnostics on the pass that failed, with the last successful frame held while you fix the source. |
| [Parameter controls](#params-and-the-uniform-node) | Named slider values you can adjust without recompiling and save with the graph. |
| [Multipass graphs](#passes-and-texture-inputs) | Up to four texture inputs per shader and eight passes per preview, with dependency ordering and cycle checks. |
| [Compute and images](#compute-passes) | Read an upstream storage buffer, colour-map it directly at Output, or [import PNG, JPEG, and WebP textures](#imported-images). |
| [Timing](#pass-timing) and [undo](#undo-and-redo) | Per-pass GPU timing on supported adapters and undo/redo for graph changes. JSON projects save atomically, keep unfinished drafts, and upgrade older formats on open. |

## Writing a shader

Write a fragment entry point named `fs_main` returning a `vec4<f32>` at location 0. It may take a `vec2<f32>` at location 0 for normalized coordinates, with `(0, 0)` at the top left:

```wgsl
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(uv.x, uv.y, 0.5, 1.0);
}
```

To animate, declare the `Globals` uniform at group 0, binding 0. Rasterloom fills it every frame and runs a clock for any shader that binds it:

```wgsl
struct Globals {
    time: f32,
    _pad: f32,
    resolution: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
```

`time` is seconds since the preview clock started, and `resolution` is the preview size in pixels. **Run** restarts that clock, so an animation replays from `time = 0`.

## Params and the Uniform node

Use a Uniform node to give a shader or compute pass up to 16 adjustable parameters, such as animation speed or scale.

1. Add a **Uniform** node from **+ Add Node**. Click its **params** port, then the **params** port on the shader or compute card.
2. Click **+** in the Uniform card's header to add a parameter. Click its name to rename it or **×** to delete it. New parameters range from 0 to 1. Edit `min` and `max` in the project file to change that range.
3. Choose **⋯ → Copy params block** on the Uniform card and paste the generated declaration into your WGSL.

The declaration maps the parameter values to group 0, binding 1. For a card with `speed` and `scale`, it looks like this.

```wgsl
struct Params {
    speed: f32,
    scale: f32,
    _pad2: f32,
    _pad3: f32,
};

@group(0) @binding(1) var<uniform> params: Params;
```

One connection carries the entire block. When a card shows a port for each parameter, you can use any of those ports to connect the block. Connecting a Uniform node to another pass moves it from its current pass.

WGSL reads the values in the order they appear on the card. If you delete `speed` from the example, `scale` moves into the first slot. Copy the declaration again and update the field references in your WGSL. Renaming a parameter keeps its slot, so the existing WGSL continues to work. If you paste the declaration with the new name, update its references too. Invalid WGSL names turn the name field red and leave the previous name in place.

## Passes and texture inputs

Connect the **color** output of one shader to a texture input on another to build a chain of passes. For example, to add a blur, click **input1** on the blur shader, then click **color** on the shader that renders the image. You can start at either port if it is free.

Each shader supports up to four texture inputs. Its card shows the connected inputs and the next free one. Choose **⋯ → Copy bindings** on the receiving shader and paste the declarations into its WGSL. With **input1** connected, the declarations look like this.

```wgsl
@group(1) @binding(0) var frame_sampler: sampler;
@group(1) @binding(1) var input1: texture_2d<f32>;
```

Use `textureSample(input1, frame_sampler, uv)` to read that input in `fs_main`. An unconnected input samples as transparent black. [Imported images](#imported-images) use the same texture inputs.

Rasterloom renders only the passes that contribute to **Output**, with each source rendered before the passes that read it. The editor rejects connections that create a cycle. When opening a project, Rasterloom rejects graphs that need more than eight passes to render **Output**.

## Compute passes

A Compute Pass runs a WGSL kernel with a `cs_main` entry point and writes to a buffer of `f32` values.

1. Add a **Compute Pass** from **+ Add Node** and click its card to edit the kernel.
2. Use **−** and **+** beside **elements** to set how many values the buffer holds.
3. Choose **⋯ → Copy buffer binding** on the compute card and paste the writable binding into the kernel.

```wgsl
@group(2) @binding(0) var<storage, read_write> values: array<f32>;
```

Rasterloom calculates the dispatch size by dividing the element count by the literal x dimension of `@workgroup_size` and rounding up. As in the starter kernel, check that the invocation's x index is less than `arrayLength(&values)` before writing. If the dispatch exceeds the GPU's workgroup limit, Rasterloom reports an error for that pass.

Compute passes use the same `Globals` and `Params` bindings as fragment shaders. Connect a Uniform node to control the kernel's parameters. Binding `Globals` starts the preview clock for the graph.

**Read the buffer in a shader.** Adding a Compute Pass reveals a **values** input on each shader card. Click the receiving shader's free **values** input, then the compute pass's **values** output. Choose **⋯ → Copy bindings** on the shader card to get the read-only declaration.

```wgsl
@group(2) @binding(0) var<storage, read> values: array<f32>;
```

**Preview the buffer directly.** Connect the compute pass to **Output**. Rasterloom lays out the values left to right, row by row, in a grid as close to square as the element count allows. The colour map shows low values in cool colours and high values in warm colours. Compute passes work with **Run**, the **Target** dropdown and **Graph → Connect Selected to Output**.

## Imported images

Use an Image node to sample a PNG, JPEG or WebP from disk.

1. Add an **Image** node from **+ Add Node** and click the file icon on its card to choose an image. The card shows the filename and dimensions.
2. Connect the **image** port to a free shader texture input such as **input1**.
3. Choose **⋯ → Copy bindings** on the shader card and paste the declarations into your WGSL. Sample the image with the same `textureSample` call shown under [texture inputs](#passes-and-texture-inputs).

Images can be up to 4096 pixels on each side. If a file fails to load, the card shows an error, the banner below the toolbar explains the failure and the input samples as transparent black.

Rasterloom stores the image path relative to the project file when possible. Keep the same folder layout when moving the project and its images. Rasterloom decodes each image on load and keeps it on the GPU. Image nodes use no render-pass slots. If your shader needs the image's aspect ratio for its UV calculations, supply it as a Uniform parameter.

## Pass timing

While the preview runs, Rasterloom shows two timing measurements.

- **On each shader or compute card**, GPU timestamps measure how long the pass took on the GPU. Card timings appear for executed passes on adapters that support timestamp queries and clear when the preview closes.
- **In the status bar**, render time measures wall-clock time for the frame, including uniform allocation, command encoding and image readback.

GPU work from consecutive passes can overlap, so adding the card timings can give a larger figure than the frame time in the status bar.

## Preview latency

Once an animated preview has warmed up, Rasterloom submits the next frame to the GPU and reads back the previous one. This overlaps rendering with readback and adds one frame of display latency. A static preview renders once per edit and waits for that frame, so the displayed result reflects the latest change.

In the Apple silicon benchmarks, pipelining reduced median render time from 2.0 ms to 1.1 ms for a single pass at 2048 × 2048 and from 2.0 ms to 0.7 ms for eight passes at 1024 × 1024.

## Controls

| Action | Input |
| --- | --- |
| Edit a shader or kernel | Click its card on the Graph Canvas |
| Move a card | Drag its header |
| Add a node | **+ Add Node** on the canvas, or **Edit → Add Fragment Shader / Add Compute Pass / Add Uniform Node** |
| Rename a node | Click its title on the card |
| Choose what the preview shows | Choose a **Target**, use **Graph → Connect Selected to Output**, or wire the pass to Output |
| Clear the preview | Click the Output node's input port, or **Graph → Disconnect Output** |
| Connect two ports | Click a free port, then a compatible port. Click the canvas background to cancel |
| Remove a connection | Click a connected port with nothing armed |
| Feed one shader into another | Click the reader’s free **input1** port, then the source shader’s **color** port |
| Import an image | **+ Add Node → Image**, then the file icon in its header |
| Feed an image into a shader | The Image card's **image** port, then the shader's **input1** port |
| Feed a buffer into a shader | Connect the compute card's **values** port to the shader's **values** input |
| Set how many values a kernel fills | The **−**/**+** beside **elements** on its card |
| Add or drop a param | **+** in the Uniform card's header, or the **×** on its row |
| Rename a param | Click its name on the card |
| Copy a WGSL declaration | **⋯** on the card that carries it |
| Delete a shader | The **×** on its card, or **Edit → Remove Selected Shader** |
| Zoom the canvas | The −/+ controls, bottom right |
| Reach a card past the pane | Scroll the Graph Canvas |
| Restart the animation | **Run** |
| Show or hide the preview | **Preview**, or the **×** on the pane |
| Undo or redo a change | ⌘Z / ⇧⌘Z, or **Edit → Undo / Redo** |
| New, open, save, quit | **File** in the toolbar |
| Open a bundled graph | **Preset** in the toolbar |

⌘Q quits. ⌘Z and ⇧⌘Z undo and redo (⌃Z and ⌃Y elsewhere), except inside a text field, where they undo the typing instead.

## Undo and redo

Use **Edit → Undo** or **Edit → Redo** for graph edits such as adding nodes, changing connections or editing WGSL. A continuous drag or a short burst of typing usually counts as one step. While a text field is focused, the keyboard shortcuts apply to that field.

Undo history covers project edits only. Opening a file, starting a new graph or loading a preset clears that history. Rasterloom prompts you if you have unsaved work before switching graphs.

## Roadmap

- [x] **v0.1** — three-pane workspace, fragment shader nodes, single Output, live compile with diagnostics, JSON projects
- [x] **v0.2a** — the `Globals` uniform and a clock, so shaders animate
- [x] **v0.2b** — a Uniform node: per-shader params at binding 1, driven by sliders and saved with the project
- [x] **v0.3** — multipass graphs: `src/graph/topo.rs` for execution order and cycle detection, with one pass sampling another's texture
- [x] **v0.4** — compute passes and `src/gpu/buffer_viz.rs` to color-map a storage buffer into a preview texture
- [x] **v0.5** — per-node GPU timing from timestamp queries, reported on each card
- [x] **v0.6** — undo and redo over the whole graph, folded by edit kind
- [x] **v0.7** — image importing: files on a shader's texture slots, decoded once and kept on the GPU

## Project layout

- `src/main.rs` starts GPUI and opens the desktop window.
- `src/state.rs` holds the active graph, shader selection, preview, and project status.
- `src/graph/model.rs` defines the nodes, their params and the edges between them. `src/graph/topo.rs` sorts those edges into the order the passes render in and rejects loops. `src/graph/io.rs` handles JSON project files, and upgrades ones written before the graph held edges.
- `src/gpu/context.rs` initializes wgpu and pools a render target a pass. `src/gpu/compiler.rs` compiles WGSL and generates the `Params`, group 1 and group 2 declarations. `src/gpu/executor.rs` fills the uniform blocks, runs each pass — drawing into its own texture or dispatching into its own buffer — and reads the last frame back. `src/gpu/buffer_viz.rs` is the built-in pass that colour-maps a buffer when a compute pass feeds the Output. `src/gpu/images.rs` decodes imported files and keeps them on the GPU between frames.
- `src/ui/textures.rs` chooses image files and reads them for the slots that sample them.
- `src/ui/edits.rs` keeps the undo stack: what the project looked like before each edit, and what a restore has to put back around it.
- `src/ui/workspace.rs` lays out the workspace and handles file dialogs. The pane implementations are in `canvas.rs`, `editor.rs`, and `viewport.rs`. `inspector.rs` holds the controls behind a card, including the Uniform node's sliders.

## Built with

- [GPUI](https://www.gpui.rs) — the hardware-accelerated UI framework from Zed Industries
- [gpui-component](https://github.com/longbridge/gpui-component) — the editor and input widgets
- [wgpu](https://wgpu.rs) — cross-platform graphics and compute
- [Zed's icon set](https://github.com/zed-industries/zed/tree/main/assets/icons) — Lucide, already sized for GPUI's `svg()`
- [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — bundled so the UI renders identically on every machine

## License

Rasterloom is available under your choice of the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE).

The icons in `assets/icons/` come from Zed and are distributed under the Lucide ISC license, reproduced in [`assets/icons/LICENSES`](assets/icons/LICENSES). The fonts in `assets/fonts/` are under the SIL Open Font License, reproduced alongside them.
