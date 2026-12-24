# 14. Pipelined preview readback

## Status

Accepted.

## Context

A preview frame is drawn into a GPU texture and shown through a
`gpui::RenderImage`, which is CPU pixel data. Between the two sits a readback:
the final texture is copied into a mappable buffer, the buffer is mapped, the
padded rows are copied down into a tight RGBA image, and gpui uploads that
image again on its way to the screen.

Measuring where a frame's time went (`where_a_frame_spends_its_time`) put the
cost of that round trip at roughly 0.37 ms of fixed submit-to-map latency plus
0.074 ms per megabyte, flat against the number of passes. At the largest preview
the app allows, 2048x2048, that was 2.0 ms of a 33 ms budget.

The obvious fix is to stop crossing to the CPU at all: render into a
GPU-resident surface and hand gpui the surface. That is not reachable from this
dependency set. gpui 0.2.2 does have a `surface()` element, but its Metal
renderer asserts the pixel buffer is
`kCVPixelFormatType_420YpCbCr8BiPlanarFullRange` and its fragment shader binds
exactly two planes, Y as `R8Unorm` and CbCr as `RG8Unorm`, then applies a fixed
BT.601 full-range matrix and returns alpha 1.0. It is a video playback path. The
only shape it accepts would subsample a shader author's chroma 4:2:0, drop
alpha, and route their colours through a matrix they did not ask for, which for
a tool whose whole job is showing exactly what a fragment shader computed is
worse than the readback. (The lower layers are all present — `wgpu::hal` is
re-exported, `wgpu_hal::metal::Device::texture_from_raw` exists,
`MTLDevice::newTextureWithDescriptor:iosurface:plane:` is reachable, and this
tree resolves a single `core-video`, `objc2` and `objc2-metal` each — so only
gpui's own ingress is in the way. gpui 0.3.0 is no escape: its published crate
contains no macOS platform code at all.)

## Decision

Keep the `RenderImage` path and stop waiting on it. A render submits its own
frame and hands back the frame submitted before it, which is by then already on
its way or arrived. The submit-to-map latency leaves the critical path; only the
bandwidth remains.

This needs two readback buffers in the pooled targets. One carries the frame in
flight while the other takes the next, so no render ever encodes against a
mapped buffer. `Gpu::flight` holds the frame in flight between calls, and
`InFlight::collect` is where its pixels and its pass timings are taken.

Three cases are not pipelined:

- **A still graph.** A graph that reads no clock is drawn once an edit, so there
  is no later call to collect its frame on, and handing back the frame before it
  would leave the preview an edit behind for as long as the graph stood still.
  A still render waits for its own frame, as before.
- **A cold start.** With nothing in flight there is only this frame to wait for.
  It is left mapped rather than released, so the call after it finds it under
  way and need not wait at all. That frame is therefore collected twice and
  shown twice, once at the start of an animation.
- **A resize.** A frame drawn at the old pane size cannot stand in for one at
  the new, so it is dropped and the next render is a cold start again.

## Consequences

An animated preview is one frame behind, which at 30 to 60 fps is 16 to 33 ms of
display latency on content that is moving anyway. A still graph, where latency
would be noticed, keeps its exact-frame behaviour, which is what
`a_shader_reads_the_params_it_was_given` asserts by reading colours back one
param change at a time.

Measured on Apple silicon, release build, median of 31 frames after warm-up, the
same animated shader both ways:

```
  1 pass, by preview size            8 passes at 1024x1024
  size        serial  pipelined      passes  serial  pipelined
  64x64       0.452m     0.196m           1  0.919m     0.525m
  512x320     0.566m     0.192m           2  1.055m     0.543m
  1024x1024   0.804m     0.244m           4  1.400m     0.511m
  2048x1400   1.533m     0.668m           8  1.993m     0.690m
  2048x2048   2.005m     1.130m
```

The frame submitted first is collected twice, and a frame reports its pass spans
only once, so one frame of an animation has nothing to say about timing. That is
why `Preview::timings` is an `Option`: `None` means this frame already reported
and the last figures still stand, while an empty `Some` means a frame that was
meant to be timed and was not, and does clear the cards. Collapsing the two into
one empty vector would have left stale figures sitting on the cards after a
genuine failure to read the timestamps.

The query set and its two buffers are pooled the same way the targets are, so a
frame does not allocate them. At most two are live at once — the frame in flight
and the one being submitted — and a graph that changes its pass count discards
the spares rather than keeping sets of a shape nothing will ask for. This was
done to take the allocation out of the frame rather than on evidence it cost
much: run-to-run variance on the measurement is wide enough that the difference
is not visible in it.

Pooling means a set may only go back once its state is known. `Timings::finish`
is the one caller of `recycle`, and it recycles on exactly two outcomes: the map
resolved and the buffer was unmapped, or the map was refused and so nothing was
mapped. A map that has *not* resolved is the third case — the callback may
still fire and leave the buffer mapped, which the next frame could neither copy
into nor map again — and unmapping it would race that callback, so such a set is
dropped rather than reused. In practice the wait on the frame's pixels completes
both maps, since both were requested against the one submission; the third case
exists so that reuse does not depend on it.

A buffer left mapped would be rejected the next time a frame copied into it, so
`InFlight` unmaps on drop, and every path that discards a frame in flight goes
through that: a resize, a failed collect, and `PreviewRenderer::forget_frame`,
which is called both when the preview is cleared and when it is hidden. Hiding
matters because the panel keeps compiling for the diagnostic while drawing
nothing, so without it a closed preview would sit on a readback buffer of up to
16 MB and show a frame from before it closed when reopened at the same size.

A test that wants a particular frame's own pixels has to ask twice; `settled`
does that, and says why. The two halves are exercised under load separately:
`overlapping_still_renders_do_not_share_a_readback_buffer` and its animated
twin run four threads against one renderer, and only the animated one reaches
the two readback buffers, `Gpu::flight` and the spare query sets. Both locks are
taken in the one order, pooled targets then frame in flight.

The door to a GPU-resident path is not closed. It needs gpui to accept a
non-planar surface, either upstream or through a `[patch.crates-io]` fork, and
nothing here would have to be undone to take it.
