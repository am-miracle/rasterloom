<h1 align="center">Rasterloom</h1>

<p align="center">A desktop workspace for writing WGSL shaders and seeing what they do as you edit.</p>

<p align="center">
  <a href="#quick-start">Run locally</a> ·
  <a href="#quick-try-gallery">Try a preset</a> ·
  <a href="#writing-a-shader">Write a shader</a> ·
  <a href="#controls">Controls</a>
</p>

[![Illustration of the Rasterloom workspace with a compute graph, WGSL editor, and noise preview](assets/gallery/compute_noise-gpui.jpg)](#quick-try-gallery)

Rasterloom is for experimenting with shaders on their own. Start with a fragment shader, put a value on a slider, or feed one pass into another to see what happens. The graph shows where the data goes, and the preview keeps the last good frame while you fix a shader error.

## Quick start

Install stable Rust with [rustup](https://rustup.rs). On macOS, install the Xcode Command Line Tools with `xcode-select --install`. If you're building on Ubuntu, use the same system packages as CI. [Linux build dependencies](.github/actions/linux-deps/action.yml)

```sh
git clone https://github.com/am-miracle/rasterloom.git
cd rasterloom
cargo run --release --locked
```

Open **Preset → Animated Plasma**. Drag **speed** on the **Plasma Controls** card to change the animation, then click **Plasma Generator** to see the WGSL behind it. **Run** renders the current graph and restarts its clock. **Preset** loads a different graph.

## Quick-try gallery

All three examples are in the **Preset** menu. You can also open their JSON files through **File → Open…**.

| Preview | Try this |
| --- | --- |
| <img src="assets/gallery/animated-plasma.webp" width="288" alt="Overlapping rainbow waves"> | **Animated Plasma**<br>Move the **scale** slider to spread the waves apart or bring them closer together.<br>[Project JSON](assets/presets/01_animated_plasma.json) |
| <img src="assets/gallery/blur-chain.webp" width="288" alt="Glowing cyan rings with softened edges"> | **Multi-Pass Blur Chain**<br>One shader draws the rings and a second blurs them. Drag **radius** from `0` to `16` to see the edges soften.<br>[Project JSON](assets/presets/02_blur_chain.json) |
| <img src="assets/gallery/compute-noise.webp" width="288" alt="Grid of blue and gold noise cells"> | **Compute Noise Field**<br>The preview colours a buffer produced by a compute shader. Raise **frequency** to make the cells smaller.<br>[Project JSON](assets/presets/03_compute_noise.json) |

## Writing a shader

Click a fragment shader card to open its editor. You can paste WGSL from an existing `.wgsl` file. **File → Open…** loads Rasterloom projects, which save the shader sources and graph together as JSON.

Rasterloom supplies the full-screen vertex stage. Your fragment shader needs an `fs_main` entry point that returns a `vec4<f32>` at location 0. If you take UV coordinates at location 0, `(0, 0)` is the top left. This one draws a simple gradient.

```wgsl
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(uv.x, uv.y, 0.5, 1.0);
}
```

Add the `Globals` binding when you need time or the preview size. `globals.time` is measured in seconds, and `globals.resolution` is measured in pixels.

```wgsl
struct Globals {
    time: f32,
    _pad: f32,
    resolution: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
```

## Params and the Uniform node

If you keep changing a number in the editor to see what looks right, put it on a slider. Add a **Uniform** node, click **+** on its card, and give the parameter a name. A node can hold up to 16 parameters. New sliders range from 0 to 1, and you can edit `min` and `max` in the project file.

Connect the Uniform card to the **params** input on a shader or compute card. One connection carries the whole block, even when the cards show a port for each parameter. A Uniform node feeds one pass at a time. On the Uniform card, choose **⋯ → Copy params block** and paste the declaration into your WGSL. For sliders named `speed` and `scale`, it looks like this.

```wgsl
struct Params {
    speed: f32,
    scale: f32,
    _pad2: f32,
    _pad3: f32,
};

@group(0) @binding(1) var<uniform> params: Params;
```

The values follow the order shown on the card. If you delete `speed`, `scale` moves into the first slot, so copy the block again and update the shader. Renaming a slider keeps its slot. If you also rename the WGSL field, update the references to it.

## Passes and texture inputs

To blur the result of another shader, click the blur shader's free **input1** port, then click **color** on the source shader. On the blur card, choose **⋯ → Copy bindings** to get the sampler and texture declarations.

```wgsl
@group(1) @binding(0) var frame_sampler: sampler;
@group(1) @binding(1) var input1: texture_2d<f32>;
```

Read the input in your fragment shader with `textureSample(input1, frame_sampler, uv)`. An unconnected input returns transparent black.

A shader can have up to four texture inputs. Rasterloom runs the passes that feed **Output**, with each source rendered before the passes that sample it. A preview can use up to eight passes, and the editor rejects connections that would create a loop.

## Compute passes

Add a **Compute Pass** to run a WGSL kernel named `cs_main`. The **−** and **+** buttons next to **elements** set the number of `f32` values in its buffer. The compute card's **⋯ → Copy buffer binding** command gives you the declaration to paste into the kernel.

```wgsl
@group(2) @binding(0) var<storage, read_write> values: array<f32>;
```

Rasterloom rounds up the dispatch using the literal x value in `@workgroup_size`. Check that your invocation's x index is below `arrayLength(&values)` before writing. Compute passes can use the same `Globals` and `Params` bindings as fragment shaders.

Connect **values** to **Output** to see the buffer as a grid of colours. To use it in a fragment shader, connect the compute output to the shader's **values** input. The shader reads the same buffer through this binding.

```wgsl
@group(2) @binding(0) var<storage, read> values: array<f32>;
```

## Imported images

Add an **Image** node, click its file icon, and choose a PNG, JPEG, or WebP up to 4096 pixels on each side. Wire **image** to a free texture input such as **input1**. The shader samples it the same way it samples another pass. Use **⋯ → Copy bindings** on the shader card for the WGSL declarations.

Rasterloom saves the path relative to the project when possible. Keep the same folder layout if you move them together. If the image can't be loaded, the app shows an error and the input samples as transparent black.

## Controls

| To do this | Use |
| --- | --- |
| Add a node | **+ Add Node** on the canvas |
| Edit a shader, rename a card, or move it | Click the card to edit, click its title to rename, or drag its header to move |
| Connect or disconnect ports | Click a free port, then a compatible port. Click a connected port on its own to remove its wire |
| Choose what the preview shows | Wire a pass to **Output** or pick it from **Target** |
| Restart the animation | **Run** |
| Show or hide the preview | **Preview** |
| Undo or redo | **Edit → Undo / Redo** |

## Undo and redo

Dragging a card or typing a short burst of WGSL usually counts as one undo step. On macOS, use **⌘Z** and **⇧⌘Z**. On Windows and Linux, use **Ctrl+Z** and **Ctrl+Y**. Inside a text field, the shortcuts apply to the text.

Opening a project, starting a new one, or loading a preset clears the graph's undo history. Rasterloom asks before discarding unsaved work.

## Pass timing

On GPUs that support timestamp queries, each shader or compute card shows how long its pass took. The status bar shows the time spent preparing, running, and reading back the frame. GPU work can overlap, so the card times don't necessarily add up to the frame time.

Animated previews display the previous frame while the GPU works on the next one. Static previews wait for the current frame so each edit shows up immediately after it renders.

## Project layout

- The graph model, pass ordering, and JSON project files live in [`src/graph`](src/graph).
- WGSL compilation, GPU passes, and preview readback live in [`src/gpu`](src/gpu).
- The canvas, editor, preview, and undo history live in [`src/ui`](src/ui).
- The built-in examples live in [`assets/presets`](assets/presets).

## Built with

Rasterloom uses GPUI for the desktop UI, gpui-component for the editor and widgets, and wgpu for graphics and compute. [GPUI](https://www.gpui.rs) · [gpui-component](https://github.com/longbridge/gpui-component) · [wgpu](https://wgpu.rs)

## License

Choose either the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE). The icons come from Zed and use the [Lucide ISC license](assets/icons/LICENSES). The bundled fonts use the SIL Open Font License. [Inter](assets/fonts/OFL-Inter.txt) · [JetBrains Mono](assets/fonts/OFL-JetBrainsMono.txt)
