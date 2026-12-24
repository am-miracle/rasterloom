# Rasterloom

A native visual shader sandbox for Rust, built on GPUI and wgpu.

Rasterloom puts a node graph, a live WGSL editor and a rendered preview in one desktop window — no browser wrapper, no game engine. Edit a fragment shader and the preview follows your keystrokes.

## Features

- **Live WGSL editing.** Type in the editor and the preview re-renders after a short pause. Compile errors appear inline under the source that failed, with wgpu's own diagnostics, wherever in the chain that source sits.
- **Animation.** Declare the `Globals` uniform and the preview starts running a clock, so `globals.time` advances frame to frame. A shader that does not ask for it stays a single still frame.
- **Uniform nodes.** Give a shader named params on sliders, wired in from a Uniform node and saved with the project. Moving a slider re-renders at once, with no recompile.
- **Last good frame.** A broken edit never blanks the preview: the last frame that compiled stays on screen while you fix the shader.
- **Multipass graphs.** Feed one shader's frame into another's texture slot, up to four a shader and eight passes a preview. The chain is sorted so each pass renders before whatever reads it, and a connection that would close a loop is refused.
- **Compute passes.** Fill a storage buffer with a `cs_main` kernel, then read it from a shader — or wire it straight to the Output and Rasterloom colour-maps it for you. The element count is the card's to set, and the dispatch follows the `@workgroup_size` the kernel declares.
- **Image importing.** Drop an Image node on the canvas, pick a PNG, JPEG or WebP, and wire it into a shader's texture slot like any other frame. The project stores the path, relative to itself where it can be, so a graph and its images move together.
- **Undo and redo.** ⌘Z walks the graph back — a wire, a deleted card, a dragged node, a typed line — and ⇧⌘Z walks it forward again. Inside a text field ⌘Z still undoes the typing, as it should.
- **Per-pass GPU timing.** Each card reports what its pass spent on the GPU in the last frame, so a slow chain says which pass is the slow one. Measured with timestamp queries where the adapter has them, and silently absent where it does not.
- **Graph with a single Output.** Add fragment shaders, then click a node's output port or pick a **Target** to choose what the preview shows.
- **Built-in vertex stage.** Rasterloom supplies the full-screen triangle and normalized coordinates, so a shader is just the pixel math.
- **JSON project files.** Save and reopen a graph, drafts included, with its params and the names you gave its cards. Saves are atomic — an interrupted write cannot truncate your work, and projects from earlier versions are upgraded as they open.
- **Starter presets.** Open one from the **Preset** menu: `01_animated_plasma.json` has `speed` and `scale` on sliders, `02_blur_chain.json` blurs an animated ring pattern through a second pass, and `03_compute_noise.json` fills a 256x256 buffer with animated cell noise, driven by a `frequency` slider and colour-mapped straight at the Output.

## Quick start

You need stable Rust via [rustup](https://rustup.rs) and your platform's graphics stack for wgpu and GPUI — Metal on macOS, Vulkan or DX12 on Windows, Vulkan on Linux. On macOS also install the Xcode Command Line Tools; GPUI compiles its Metal shaders at runtime.

```sh
git clone https://github.com/am-miracle/rasterloom.git
cd rasterloom
cargo run --release
```

`cargo run` works too, and dependencies are compiled with optimizations in debug builds so the preview stays responsive while you iterate on `src/`.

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

A Uniform node gives one shader up to sixteen named params, each a row on its card. Add it from **+ Add Node**, click its port and then the shader's **params** port to attach it, then build the block on the card itself: **+** in its header adds a param, clicking a name opens it for renaming, and the **×** on a row drops it. One Uniform node feeds one shader, so attaching it elsewhere moves it.

Their values go into a `Params` block at group 0, binding 1. The shader declares the matching struct itself, as it does for `Globals`, and **Copy params block** in the card's **⋯** menu puts the generated declaration on the clipboard:

```wgsl
struct Params {
    speed: f32,
    scale: f32,
    _pad2: f32,
    _pad3: f32,
};

@group(0) @binding(1) var<uniform> params: Params;
```

One connection carries the whole block, so an empty card shows a single **params** port and a card with members shows one port per param. Any of them, on either card, stands for all of them.

Members follow the order the node lists its params in, so renaming or reordering one changes the declaration the shader has to match. A name has to work as a WGSL member name, and the field turns red and keeps the stored name if it will not. New params range from 0 to 1; to widen that, edit `min` and `max` in the project file.

Why the block sits there, what the padding is for and which names are refused are in [ADR 0007](docs/adr/0007-params-at-group-zero-binding-one.md).

## Passes and texture inputs

A shader can sample what another shader rendered. Click the source shader's **color** port, then the **input1** port on the shader that should read it — two clicks, in either order, because a shader has four slots and which one a wire lands on has to be said rather than assumed. A card shows the slots it is using plus the next free one, so it grows a row at a time.

The frames arrive at group 1, and the card's **⋯** menu copies the declaration for the slots it is carrying:

```wgsl
@group(1) @binding(0) var frame_sampler: sampler;
@group(1) @binding(1) var input1: texture_2d<f32>;
```

An imported image arrives on these same slots and reads exactly the same way; see [Imported images](#imported-images). Every slot is bound whether a shader declares it or not; an unconnected one reads as transparent black. The passes are sorted from the Output backwards, so each renders before whatever reads it and a shader no chain reaches is not rendered at all. A connection that would leave a shader reading its own frame back is refused as you make it, and a chain deeper than eight passes is refused as the file opens.

Why group 1, why four slots and why the names are fixed are in [ADR 0008](docs/adr/0008-frames-at-group-one.md); why wiring takes two clicks is in [ADR 0009](docs/adr/0009-wiring-takes-two-clicks.md).

## Compute passes

A Compute Pass node runs WGSL with a `cs_main` entry point and fills one buffer of `f32` values. Add it from **+ Add Node**, click its card to edit the kernel, and set how many values it fills with the **−** and **+** beside **elements** on the card.

The buffer arrives at group 2, and **Copy buffer binding** in the card's **⋯** menu puts the declaration on the clipboard:

```wgsl
@group(2) @binding(0) var<storage, read_write> values: array<f32>;
```

A kernel reads `Globals` and its `Params` at the same addresses a shader does, so a Uniform node attaches to a compute card exactly as it does to a shader, and a kernel that binds `Globals` runs the clock for the whole graph.

To read the buffer back, click the compute card's **values** port and then the **values** port on a shader — that port appears on every shader card once the graph holds a compute pass. The shader declares the same binding read-only, which is what its own **⋯** menu copies:

```wgsl
@group(2) @binding(0) var<storage, read> values: array<f32>;
```

Wiring a compute pass straight to the Output shows the buffer itself: Rasterloom colour-maps the values row-major over as square a grid as the count allows, cold to hot. A compute pass is a target like any shader, so **Run**, the **Target** dropdown and **Graph → Connect Selected to Output** all reach it.

The dispatch is the element count divided by the `@workgroup_size` the kernel declares, rounded up, so guard against `arrayLength(&values)` as the starter kernel does. The width has to be a literal on x rather than an `override`, and a count wide enough to need more workgroups than your GPU dispatches at once is refused with a diagnostic naming the card.

Why group 2, how the dispatch is counted and why the colour map is not a node are in [ADR 0010](docs/adr/0010-buffers-at-group-two.md).

## Imported images

An Image node reads a file from disk and hands its pixels to a shader's texture slot. Add one from **+ Add Node**, click the file icon in its header to choose a PNG, JPEG or WebP, and wire its **image** port to a shader's **input1**. The slot is the same one another pass's frame arrives on, so the shader declares nothing special — **Copy bindings** in the shader card's **⋯** menu gives the declaration either way:

```wgsl
@group(1) @binding(1) var input1: texture_2d<f32>;
```

The card shows the file's name and the size it came back as. A file that cannot be read marks the card and says why in the banner under the toolbar; the slot falls back to a blank frame, so one bad file never stops the preview.

The path is stored relative to the project file wherever it can be, so moving a graph and its images together keeps them connected. Images are decoded once and kept on the GPU, not re-read every frame, and an Image node is not a pass — it costs none of the eight a preview renders.

Images up to 4096 px a side are imported; a larger file is refused rather than quietly scaled. A shader sees normalized `uv` and nothing about the image's shape, so pass the aspect ratio in through a Uniform param if the math needs it. The reasoning is in [ADR 0013](docs/adr/0013-images-by-reference.md).

## Pass timing

While the preview is running, each shader and compute card shows what that pass spent on the GPU in its last frame, beside the card's kind. The figure comes from GPU timestamps, so it measures the pass itself rather than the wait around it, and the cards fall silent when the preview is closed.

It will not add up to the render cost in the status bar, in either direction. That one is wall-clock around the whole frame — allocating the uniform blocks, encoding and reading the image back included — so a graph with fast passes and a slow frame is spending its time outside the passes. And because the GPU pipelines consecutive passes, a long chain's figures can add up to *more* than the frame they ran in: each says what that pass cost, not what share of the frame it took. On an adapter without timestamp queries the cards simply show no figure; nothing else changes. The details are in [ADR 0011](docs/adr/0011-per-pass-gpu-timing.md).

## Preview latency

An animated preview shows the frame before the one it just submitted, so a render never stops to wait for its own pixels to come back from the GPU. That cut the wall clock around a frame by 44 to 70 percent depending on size — a 2048x2048 preview went from 2.0 ms to 1.1 ms, and an eight-pass chain at 1024x1024 from 2.0 ms to 0.7 ms — at the cost of one frame of display latency on content that is moving anyway.

A graph that reads no clock is not pipelined: it is drawn once an edit, so it waits for its own frame and always shows exactly what you last changed. The reasoning, including why the preview is not handed to the GPU-resident `surface()` element instead, is in [ADR 0014](docs/adr/0014-pipelined-preview-readback.md).

## Controls

| Action | Input |
| --- | --- |
| Edit a shader or kernel | Click its card on the Graph Canvas |
| Move a card | Drag its header |
| Add a node | **+ Add Node** on the canvas, or **Edit → Add Fragment Shader / Add Compute Pass / Add Uniform Node** |
| Rename a node | Click its title on the card |
| Choose what the preview shows | Click a pass's output port, the **Target** dropdown, or **Graph → Connect Selected to Output** |
| Clear the preview | Click the Output node's input port, or **Graph → Disconnect Output** |
| Connect two ports | Click one, then the other; a click on the graph cancels |
| Remove a connection | Click a connected port with nothing armed |
| Feed one shader into another | Its **color** port, then the reader's **input1** port |
| Import an image | **+ Add Node → Image**, then the file icon in its header |
| Feed an image into a shader | The Image card's **image** port, then the shader's **input1** port |
| Feed a buffer into a shader | The compute card's **values** port, then the shader's |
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

Every change to the graph is undoable: adding or deleting a node, wiring or unwiring a port, moving a slider, renaming a card or a param, stepping an element count, dragging a card, and editing WGSL. A run of the same kind of change folds into one step, so typing a line or dragging a card comes back in one ⌘Z rather than in dozens.

Opening a file, starting a new graph and loading a preset clear the stack rather than joining it — those replace the graph outright, and the unsaved-work prompt is what protects them. Undo does not reach the preview, the zoom or the pane layout, which are not the project. Why it stores whole projects, and how ⌘Z stays out of the editor's own undo, are in [ADR 0012](docs/adr/0012-undo-by-project-snapshot.md).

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

Decisions behind the shader interface, the Output connection, the uniform blocks, the texture inputs and the save format are recorded in [`docs/adr/`](docs/adr).

## Built with

- [GPUI](https://www.gpui.rs) — the hardware-accelerated UI framework from Zed Industries
- [gpui-component](https://github.com/longbridge/gpui-component) — the editor and input widgets
- [wgpu](https://wgpu.rs) — cross-platform graphics and compute
- [Zed's icon set](https://github.com/zed-industries/zed/tree/main/assets/icons) — Lucide, already sized for GPUI's `svg()`
- [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — bundled so the UI renders identically on every machine

## License

Rasterloom is available under your choice of the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE).

The icons in `assets/icons/` come from Zed and are distributed under the Lucide ISC license, reproduced in [`assets/icons/LICENSES`](assets/icons/LICENSES). The fonts in `assets/fonts/` are under the SIL Open Font License, reproduced alongside them.
