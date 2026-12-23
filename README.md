# Rasterloom

A native visual shader sandbox for Rust, built on GPUI and wgpu.

Rasterloom puts a node graph, a live WGSL editor and a rendered preview in one desktop window — no browser wrapper, no game engine. Edit a fragment shader and the preview follows your keystrokes.

## Features

- **Live WGSL editing.** Type in the editor and the preview re-renders after a short pause. Compile errors appear inline under the source, with wgpu's own diagnostics.
- **Animation.** Declare the `Globals` uniform and the preview starts running a clock, so `globals.time` advances frame to frame. A shader that does not ask for it stays a single still frame.
- **Uniform nodes.** Give a shader named params on sliders, wired in from a Uniform node and saved with the project. Moving a slider re-renders at once, with no recompile.
- **Last good frame.** A broken edit never blanks the preview: the last frame that compiled stays on screen while you fix the shader.
- **Multipass graphs.** Feed one shader's frame into another's texture slot, up to four a shader and eight passes a preview. The chain is sorted so each pass renders before whatever reads it, and a connection that would close a loop is refused.
- **Graph with a single Output.** Add fragment shaders, then click a node's output port or pick a **Target** to choose what the preview shows.
- **Built-in vertex stage.** Rasterloom supplies the full-screen triangle and normalized coordinates, so a shader is just the pixel math.
- **JSON project files.** Save and reopen a graph, drafts included, with its params and the names you gave its cards. Saves are atomic — an interrupted write cannot truncate your work, and projects from earlier versions are upgraded as they open.
- **Starter presets.** Open one from the **Preset** menu: `01_animated_plasma.json` has `speed` and `scale` on sliders, and `02_blur_chain.json` blurs an animated ring pattern through a second pass.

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

Every slot is bound whether a shader declares it or not; an unconnected one reads as transparent black. The passes are sorted from the Output backwards, so each renders before whatever reads it and a shader no chain reaches is not rendered at all. A connection that would leave a shader reading its own frame back is refused as you make it, and a chain deeper than eight passes is refused as the file opens.

Why group 1, why four slots and why the names are fixed are in [ADR 0008](docs/adr/0008-frames-at-group-one.md); why wiring takes two clicks is in [ADR 0009](docs/adr/0009-wiring-takes-two-clicks.md).

## Controls

| Action | Input |
| --- | --- |
| Edit a shader | Click its card on the Graph Canvas |
| Move a card | Drag its header |
| Add a node | **+ Add Node** on the canvas, or **Edit → Add Fragment Shader / Add Uniform Node** |
| Rename a node | Click its title on the card |
| Choose what the preview shows | Click the shader's output port, the **Target** dropdown, or **Graph → Connect Selected to Output** |
| Clear the preview | Click the Output node's input port, or **Graph → Disconnect Output** |
| Connect two ports | Click one, then the other; a click on the graph cancels |
| Remove a connection | Click a connected port with nothing armed |
| Feed one shader into another | Its **color** port, then the reader's **input1** port |
| Add or drop a param | **+** in the Uniform card's header, or the **×** on its row |
| Rename a param | Click its name on the card |
| Copy a WGSL declaration | **⋯** on the card that carries it |
| Delete a shader | The **×** on its card, or **Edit → Remove Selected Shader** |
| Zoom the canvas | The −/+ controls, bottom right |
| Reach a card past the pane | Scroll the Graph Canvas |
| Restart the animation | **Run** |
| Show or hide the preview | **Preview**, or the **×** on the pane |
| New, open, save, quit | **File** in the toolbar |
| Open a bundled graph | **Preset** in the toolbar |

⌘Q quits; no other keyboard shortcuts are wired up yet.

## Roadmap

- [x] **v0.1** — three-pane workspace, fragment shader nodes, single Output, live compile with diagnostics, JSON projects
- [x] **v0.2a** — the `Globals` uniform and a clock, so shaders animate
- [x] **v0.2b** — a Uniform node: per-shader params at binding 1, driven by sliders and saved with the project
- [x] **v0.3** — multipass graphs: `src/graph/topo.rs` for execution order and cycle detection, with one pass sampling another's texture
- [ ] **v0.4** — compute passes and `src/gpu/buffer_viz.rs` to color-map a storage buffer into a preview texture
- [ ] **Later** — texture importing, undo and redo, per-node GPU timing

## Project layout

- `src/main.rs` starts GPUI and opens the desktop window.
- `src/state.rs` holds the active graph, shader selection, preview, and project status.
- `src/graph/model.rs` defines the nodes, their params and the edges between them. `src/graph/topo.rs` sorts those edges into the order the passes render in and rejects loops. `src/graph/io.rs` handles JSON project files, and upgrades ones written before the graph held edges.
- `src/gpu/context.rs` initializes wgpu and pools a render target a pass. `src/gpu/compiler.rs` compiles WGSL and generates the `Params` and group 1 declarations, and `src/gpu/executor.rs` fills the uniform blocks, renders each pass into its own texture and reads the last one back.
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
