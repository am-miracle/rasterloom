# Wiring takes two clicks

A connection is made by clicking the port it leaves from and then the port it arrives at, in either order. The first click arms a port, the second connects the two, and a click on the graph itself puts an armed port back down.

Until [0008](0008-frames-at-group-one.md) a click on one port was enough, because every sink was implicit: a graph held one Output, and a shader held one `Params` input, so there was only ever one place a wire could land. A shader that reads four frames has no such single answer, and a drag would have to be distinguished from the drag that moves a card.

Clicking a port that is already connected, with nothing armed, removes that connection instead of arming. That keeps the one-click detach the canvas had, and it means the two gestures never compete: arming only happens on a source or on a free slot.

A pair of ports that cannot be joined re-arms at the port just clicked rather than reporting anything. Reaching for a second source after changing your mind is a likely thing to do, and an error for it would be noise. A connection the graph refuses outright — one that would leave a shader reading its own frame back — does say so, because nothing about the two ports explains why it did not take.
