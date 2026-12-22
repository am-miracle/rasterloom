# Rasterloom

Rasterloom is a workspace for authoring visual shader and compute pipelines.

## Language

**Graph**

A collection of nodes and connections that defines a shader or compute pipeline.

**Project file**

A saved graph with the shader source as authored, including unfinished drafts.

**Fragment Shader node**

A node that contains the user’s WGSL fragment stage for producing an image across the full Preview.

**Output node**

The single node in a graph that determines which connected image appears in the Preview.

**Preview**

The workspace pane that displays the image supplied through an Output node.
