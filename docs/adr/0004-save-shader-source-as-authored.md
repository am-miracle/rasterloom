# Project files store shader source as authored

Saving writes the current WGSL of every shader, including drafts that do not compile. A sandbox is where unfinished work lives, so refusing to save a broken draft, or saving a last-known-good version instead, would lose the edit the user was in the middle of. Reopening a project recompiles the shader connected to Output and starts with an empty Preview until that compile succeeds, since no frame has been rendered yet in the new session.
