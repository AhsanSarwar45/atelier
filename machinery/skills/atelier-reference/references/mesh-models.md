# Mesh models

`kind: "mesh"` draws indexed triangles in two linked views: an orbitable overview, and the
moving camera that omits rejected clusters. Selecting a cluster shows its sphere, normal
cone and why it was rejected.

## Contract

Unknown and null fields are rejected. No code, shaders, textures or custom bounds. At most
1 MiB.

- `version`: `1`; `kind`: `"mesh"`.
- `title`: nonempty string, at most 200 characters.
- `description`: optional nonempty string, at most 1,000 characters. Explain
  the geometry, units, intended comparison and omitted rendering stages.
- `vertices`: 3–4,096 points, each `[x,y,z]`. Coordinates must be finite and
  have absolute value at most 1,000. All coordinates share one world space.
- `meshlets`: 1–128 objects with only `id`, `label`, and `triangles`.
  IDs start with an ASCII letter, then contain letters, digits, underscores
  or hyphens, with at most 64 characters; IDs are unique. Labels are nonempty,
  at most 200 characters. `triangles` is a flat array of global vertex indices,
  three per triangle, containing 3–384 entries (1–128 triangles). Every index
  is an integer referring to `vertices`. The whole model allows at most 8,192
  triangles. Triangles are counter-clockwise when viewed from their front.
  Degenerate triangles are rejected: the squared cross-product magnitude
  must exceed `1e-20`. Duplicate points are allowed if triangles remain valid.
- `camera`: object with exactly the fields below.
  - `target`: `[x,y,z]` with the same coordinate limits as vertices.
  - `distance`: greater than zero and at most 1,000.
  - `elevation`: degrees above the XZ plane, from -80 to 80.
  - `startAzimuth`, `endAzimuth`: degrees from -720 to 720. Zero places the
    camera along +Z from the target; positive angles move toward +X. Playback
    interpolates these angles directly, so 0 to 360 makes a full turn.
  - `fov`: vertical field of view in degrees, 10–100.
  - `near`: positive near clipping distance.
  - `far`: greater than `near`, at most 2,000.
- `duration`: seconds for the camera traversal, 5–120. This controls playback,
  not measured GPU performance.

## Culling

- Sphere: midpoint of the cluster's bounding box to its farthest vertex.
- Frustum: rejected only when the whole sphere is outside a plane. It takes precedence.
- Normal cone: rejected when `dot(v,a) > sin(h) * length(v) + r`, with
  `v = center - cameraPosition`, axis `a`, half-angle `h`, radius `r`. Off when the normals
  do not fit in a hemisphere.
- A retained cluster is a candidate, not necessarily visible. No occlusion culling, LOD,
  mesh shaders or GPU timing: do not claim them.

## Examples

- [mesh-torus.json](mesh-torus.json): 1,024 triangles in 32 meshlets. Narrow the field of
  view from 36 to 18 degrees to see frustum rejection.
- [mesh-folded.json](mesh-folded.json): eight one-sided panels. From behind, the cone test
  can reject them all.

Before presenting, play it, pause at several angles and select a cluster of each kind.
