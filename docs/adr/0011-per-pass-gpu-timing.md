# Each pass is timed on the GPU, when the GPU can time it

A card shows what its pass spent on the GPU in the last frame. The figure comes from timestamp queries, not from the clock: the executor creates a query set with a slot for each pass's begin and end stamp, writes them through `timestamp_writes` on the pass descriptor, resolves the set into a buffer and reads it back in the same submission as the image, so timing costs no extra round trip. Ticks become nanoseconds through `Queue::get_timestamp_period`.

Only `TIMESTAMP_QUERY` is asked for, and only on an adapter that has it. Begin-and-end-of-pass stamps need nothing more; stamps *inside* a pass would need `TIMESTAMP_QUERY_INSIDE_PASSES`, which is rarer and buys nothing at a card's granularity. An adapter without the feature renders exactly as before and reports no times, with no diagnostic: a missing figure is not an error, and a preview that refused to run because it could not be measured would be worse than one that runs unmeasured.

Timing is best effort after that too. A poll that fails, a buffer that will not map, or a stamp pair that reads back unwritten yields no times rather than a failed frame, and a pair whose end precedes its begin reads as no time rather than as a wild one.

Times are reported one per pass the caller named, in that order, so the UI resolves them to cards through `preview_order`, the same index-to-node map a diagnostic's `Failure::at` goes through. The colour map `buffer_viz` appends past the end of a compute Output is not a card of its own, so its time folds into the pass whose buffer it was showing, for the same reason [0010](0010-buffers-at-group-two.md) keeps it out of the graph.

These figures will not sum to the render cost the status bar reports. That one is wall-clock around the whole submission, including compiling, writing the uniform blocks, and waiting for the readback to map; these cover only the time the GPU spent inside each pass. A graph whose passes are all fast and whose frame is still slow is being told something true by both.

The cards fall silent whenever nothing is being drawn — a closed preview, a cleared frame — rather than holding the last figures, since a stale time beside a live card reads as a current one.
