# Rasterloom

A native visual shader sandbox for Rust, built on GPUI and wgpu.

Rasterloom puts a node graph, a live WGSL editor and a rendered preview in one desktop window — no browser wrapper, no game engine. Edit a fragment shader and the preview follows your keystrokes.

## Features (v0.1)

- **Live WGSL editing.** Type in the editor and the preview re-renders after a short pause. Compile errors appear inline under the source, with wgpu's own diagnostics.
- **Animation.** Declare the `Globals` uniform and the preview starts running a clock, so `globals.time` advances frame to frame. A shader that does not ask for it stays a single still frame.
- **Last good frame.** A broken edit never blanks the preview: the last frame that compiled stays on screen while you fix the shader.
- **Graph with a single Output.** Add fragment shaders, then click **Connect** or drag a node onto the Output card to choose what the preview shows.
- **Built-in vertex stage.** Rasterloom supplies the full-screen triangle and normalized coordinates, so a shader is just the pixel math.
- **JSON project files.** Save and reopen a graph, drafts included. Saves are atomic — an interrupted write cannot truncate your work.
- **Starter preset.** `assets/presets/01_animated_plasma.json` is ready to open.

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

`time` is seconds since the preview clock started, and `resolution` is the preview size in pixels. **Run** restarts that clock, so an animation replays from `time = 0`. Group 0, binding 1 is reserved for the per-shader params a Uniform node will fill, so leave it alone for now.

## Controls

| Action | Input |
| --- | --- |
| Edit a shader | Click its card on the Graph Canvas |
| Move a card | Drag its header |
| Add a shader | **Add Node**, or **Edit → Add Fragment Shader** |
| Choose what the preview shows | Click the shader's output port, the **Target** dropdown, or **Graph → Connect Selected to Output** |
| Clear the preview | Click the Output node's input port, or **Graph → Disconnect Output** |
| Delete a shader | The **×** on its card, or **Edit → Remove Selected Shader** |
| Zoom the canvas | The −/+ controls, bottom right |
| Restart the animation | **Run** |
| Show or hide the preview | **Preview**, or the **×** on the pane |
| New, open, save, quit | **File** in the toolbar |

⌘Q quits; no other keyboard shortcuts are wired up yet.

## Roadmap

- [x] **v0.1** — three-pane workspace, fragment shader nodes, single Output, live compile with diagnostics, JSON projects
- [x] **v0.2a** — the `Globals` uniform and a clock, so shaders animate
- [ ] **v0.2b** — a Uniform node: per-shader params at binding 1, driven by sliders and saved with the project
- [ ] **v0.3** — multipass graphs: `src/graph/topo.rs` for execution order and cycle detection, with one pass sampling another's texture
- [ ] **v0.4** — compute passes and `src/gpu/buffer_viz.rs` to color-map a storage buffer into a preview texture
- [ ] **Later** — texture importing, undo and redo, per-node GPU timing

## Project layout

- `src/main.rs` starts GPUI and opens the desktop window.
- `src/state.rs` holds the active graph, shader selection, preview, and project status.
- `src/graph/model.rs` defines the shader nodes and Output connection. `src/graph/io.rs` handles JSON project files.
- `src/gpu/context.rs` initializes wgpu. `src/gpu/compiler.rs` compiles WGSL, and `src/gpu/executor.rs` renders the preview image.
- `src/ui/workspace.rs` lays out the workspace and handles file dialogs. The pane implementations are in `canvas.rs`, `editor.rs`, and `viewport.rs`. `inspector.rs` holds the active node's controls, where the Uniform node's sliders will go.

Decisions behind the shader interface, the Output connection and the save format are recorded in [`docs/adr/`](docs/adr).

## Built with

- [GPUI](https://www.gpui.rs) — the hardware-accelerated UI framework from Zed Industries
- [gpui-component](https://github.com/longbridge/gpui-component) — the editor and input widgets
- [wgpu](https://wgpu.rs) — cross-platform graphics and compute
- [Zed's icon set](https://github.com/zed-industries/zed/tree/main/assets/icons) — Lucide, already sized for GPUI's `svg()`
- [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — bundled so the UI renders identically on every machine

## License

Rasterloom is available under your choice of the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE).

The icons in `assets/icons/` come from Zed and are distributed under the Lucide ISC license, reproduced in [`assets/icons/LICENSES`](assets/icons/LICENSES). The fonts in `assets/fonts/` are under the SIL Open Font License, reproduced alongside them.
