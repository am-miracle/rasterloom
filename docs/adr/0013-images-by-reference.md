# An Image node stores a path, not pixels

An Image node holds the file it reads, not the file's contents. A 2048 px texture is some megabytes; embedding one as base64 would be rewritten on every atomic save, and — the part that matters more here — `Project` derives `PartialEq`, which the unsaved-work check runs on every keystroke and which [0012](0012-undo-by-project-snapshot.md) leans on for every undo entry and every republish. Comparing megabytes of pixels on each of those would be paid continuously for a convenience that is paid once.

Paths are stored relative to the project file wherever they can be, and resolved back to absolute as the file opens. A graph and the images beside it then move together, and a project written on one machine does not carry another's home directory inside it. A file somewhere else entirely keeps its own path, since there is nothing better to say about it.

The decoded pixels live outside the project, in a cache keyed by path and owned by the renderer. An uploaded image outlives the frame that asked for it: a preview re-renders many times a second, and decoding a photograph each time would cost more than every pass put together. The cache is trimmed to what the graph still names whenever a path changes or a file replaces the graph.

An imported image is a *frame*, so it arrives on a shader's existing texture slots — the same `input1`..`input4` another pass's output arrives on, behind the same shared sampler. Group 1 needs no new bindings and [0008](0008-frames-at-group-one.md) stands unchanged. A slot carries one or the other, which the one-edge-per-sink rule already enforced.

What a slot carries is therefore no longer a pass index. `Stage::Render` names each slot a `Source`: blank, an earlier pass of this chain, or a file. An image is bound straight into the slot rather than blitted through a pass of its own, which would have cost a full-screen draw per image per frame and one of the `PASSES_MAX` slots the author was counting on. For the same reason an Image node is not a pass at all: it orders nothing, it can close no loop, and it takes no `Params` block.

Pixels are uploaded as `Rgba8Unorm` rather than an sRGB format, so a shader samples the bytes the file holds, exactly as it samples a pass's own frame. Nothing is gamma-converted on the way in.

A file is untrusted input. Its dimensions are read before any of it is decoded, and one larger than `IMAGE_MAX` a side — or than the adapter's own limit — is refused there, before anything is allocated for it. Refused rather than quietly scaled: an author who asked for a 12000 px texture is better told so than handed a different one. A file that fails to decode marks its card and reports why in the workspace banner; the slot reading it falls back to blank, so one bad file does not stop the frame.

The shader sees normalized uv and nothing about the image's shape. `Globals` is a 16-byte block whose two halves are the clock and the preview's own resolution, and widening it to carry a per-slot aspect ratio would break what [0005](0005-globals-uniform-at-group-zero.md) fixed. An author who needs the aspect passes it through a Uniform param, which is one slider and no new contract.
