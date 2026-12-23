# A pass reads other passes' frames at group 1

A shader samples the frames of up to `TEXTURES_MAX` other shaders. They arrive at group 1: the shared sampler at binding 0, then one `texture_2d<f32>` a slot at bindings 1 upward, named `frame_sampler` and `input1` through `input4`.

Every slot is bound on every pass, whether the shader declares it or not. A slot the graph leaves empty carries a 1×1 blank texture, so one bind group layout still serves every shader — the property [0005](0005-globals-uniform-at-group-zero.md) and [0007](0007-params-at-group-zero-binding-one.md) rest on. Binding a variable number of textures would mean a pipeline layout a shader, and a saved shader's bindings renumbering as the graph around it changed.

The capacity is fixed for the same reason the `Params` block's is. Four is what a 164 px card can show without the rows crowding out the params above them; raising it later adds bindings at the end, which is additive, so only lowering it would break a saved shader.

Unlike a param, a frame's name is not the author's to choose. A param is a struct member the author writes and reads back, so it has to be their word; a frame is one of four fixed addresses, and naming it after the card it comes from would mean a shader's source changing when a card is renamed. The slot number is the name.

The shader declares these bindings itself, as it does for `Globals` and `Params`, and the card's menu copies the declaration for the slots it is carrying:

```wgsl
@group(1) @binding(0) var frame_sampler: sampler;
@group(1) @binding(1) var input1: texture_2d<f32>;
```

Group 2 is left for the storage buffers a compute pass will write, so compute extends the layout rather than renumbering it. For the same reason the two blocks at group 0 are already visible to the compute stage, which costs nothing while nothing dispatches.
