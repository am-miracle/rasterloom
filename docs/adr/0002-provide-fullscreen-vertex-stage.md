# Rasterloom provides the full-screen vertex stage

In v0.1, Rasterloom supplies the vertex stage and passes normalized image coordinates to the user’s WGSL fragment stage. Keeping geometry setup in the app lets a user start with a gradient and keeps the shader source focused on how pixels are shaded. Saved shaders depend on this fragment interface.
