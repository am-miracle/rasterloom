# A Uniform node fills Params at group 0, binding 1

A Uniform node declares named params with a range, and Rasterloom writes their values into a `Params` block at group 0, binding 1 — the address [0005](0005-globals-uniform-at-group-zero.md) reserved for it. The block holds a fixed sixteen `f32` slots whether or not a Uniform node is connected, so the one bind group layout and the one pipeline layout that ADR 0005 argues for still describe every shader, and a shader with no params binds the same zero-filled buffer rather than a different layout. Sixteen sliders is more than a fragment stage wants to read by hand, and the alternative — a layout per param count — would recompile every pipeline whenever a slider is added.

The shader declares the struct itself, as it does for `Globals`. Generating a prelude and prepending it to the source would shift the line numbers in every wgpu diagnostic the editor shows, and [0004](0004-save-shader-source-as-authored.md) says a project stores the WGSL the user wrote. Instead the Uniform card's menu copies the declaration the current params generate, to paste in:

```wgsl
struct Params {
    warp: f32,
    gain: f32,
    _pad2: f32,
    _pad3: f32,
};

@group(0) @binding(1) var<uniform> params: Params;
```

Values are written in slot order, which is the order the node lists its params, so the generated declaration is what keeps a name pointing at its own slider; renaming or reordering params in the node changes the snippet the shader must match. The padding to a multiple of four slots is what the uniform address space requires of a struct, and a shader that declares fewer slots than the block carries is valid against it, so pasting a two-param declaration against the sixteen-slot buffer compiles. A param name must therefore be usable as a WGSL member name: a project that stores a duplicate, a name that is not an identifier, or one of the words naga reserves is refused on open rather than generating a declaration that cannot parse. The check reads naga's own `RESERVED` list rather than a copy of the keyword table, so it covers reserved words such as `class` that are not keywords, and it rejects the `_pad` prefix, which belongs to the generated padding.

One Uniform node feeds one Fragment Shader node, because binding 1 is one block. Connecting a second replaces the first.
