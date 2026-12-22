# The Preview keeps the last successful frame

While a shader stays connected to Output and an edit fails to compile, the Preview holds the last frame that did compile and the editor shows the diagnostic. Blanking the Preview on every broken keystroke would make ordinary editing flicker, and a stale frame next to its own error message reads as the work in progress rather than a crash. Switching Output to a different shader clears the frame, because the held image no longer describes what is connected. The Preview fills again once the newly connected shader compiles.
