# Rendering models

`kind: "render"` evaluates a bounded numerical model into 2–4 synchronized panes with
sliders, a timeline and a pixel inspector. It is not a GPU benchmark or a shader host.

## Contract

`version: 1`, `kind`, `title`, optional `description` (1,000 characters): question, units,
assumptions, omissions.

- `width`, `height`: integers 1–64. Pixel coordinates start at (0,0), top left.
- `frames`: integer 1–60; frame indices start at 0.
- `fps`: integer 1–30, playback speed only. It is not a measured performance.
- `parameters`: 0–8 `{id,label,min,max,step,value}` objects. IDs must be unique
  and cannot be `x`, `y`, `width`, `height`, or `frame`. Bounds increase, step is
  positive and no larger than the span, and value must be in range.
- `buffers`: 1–8 `{id,label,channels,values,initial?}` objects in calculation
  order. `channels` contains 1–4 unique channel labels. `values` contains one
  expression per channel. Optional `initial` gives one number per channel;
  otherwise it is zero. It describes the entire buffer before frame 0.
- `views`: 2–4 `{id,label,buffer,display,channels,range,encoding?}` objects.
  `buffer` names an existing buffer. `display` is `scalar`, `vector`, or `rgb`;
  `channels` is respectively 1, 2, or 3 zero-based channel indices. `range` is
  `[min,max]`, with min < max, and stays fixed across frames for comparison.
  Scalar displays grayscale. Vector displays the first channel as red, second
  as green, and a fixed half-intensity blue; it is not an arrow plot.
  RGB optionally uses `encoding: "linear"` to convert normalized linear RGB to
  sRGB for display; omitted or `"raw"` applies no transfer function.

All IDs use letters, numbers, underscores or hyphens, start with a letter and
have at most 64 characters. Labels are nonempty and at most 200 characters.
Numeric literals, parameter bounds and display ranges must be finite and have
absolute value at most 1,000,000. Unknown fields and null optional fields fail
validation. Every buffer and view needs a unique ID in its own list.

Values outside `range` are clipped only on screen, never in the buffer.

## Expressions

A number, a variable (parameter IDs, `x`, `y`, `width`, `height`, `frame`) or an array:

| Form | Meaning |
|---|---|
| `["add",a,b]`, `sub`, `mul`, `div` | Arithmetic |
| `["mod",a,b]` | Remainder, with the sign of a |
| `["min",a,b]`, `["max",a,b]` | Minimum, maximum |
| `["abs",a]`, `floor`, `sin`, `cos`, `sqrt` | Unary math; angles in radians |
| `["lt",a,b]`, `le`, `gt`, `ge`, `eq` | Comparison, returns 1 or 0 |
| `["and",a,b]`, `["or",a,b]` | Nonzero means true; returns 1 or 0 |
| `["if",condition,yes,no]` | Only the selected branch is evaluated |
| `["mix",a,b,t]` | a × (1−t) + b × t; t is not implicitly clamped |
| `["clamp",value,min,max]` | Clamp a scalar |
| `["sample",buffer,channel,x,y,"current"]` | Read an earlier buffer this frame |
| `["sample",buffer,channel,x,y,"previous"]` | Read any buffer one frame earlier |

- Samples are nearest-neighbour: floor(coordinate + 0.5), clamped to the edges. Test
  bounds yourself before reprojecting. No implicit bilinear filter.
- `"current"` reads only earlier buffers; `"previous"` reads any, and `initial` at
  frame 0.
- Buffers are float32. Division by zero, nonfinite results or magnitudes over 1e12
  report an error.
- Limits: depth 12, 512 nodes in all buffers,
  width × height × frames × nodes ≤ 6,000,000, 10 seconds.

## Examples

- `references/render-taa.json`: temporal accumulation with depth rejection. At frame 1,
  pixel (4,8), red is ≈0.777 without rejection and ≈0.08 with it. Not full TAA.
- `references/render-filter.json`: separable blur and unsharp mask. At (11,8), amount 1
  gives ≈1.033333.

Check a small case with known numbers before presenting. Label every buffer and
parameter. Say what the model omits.
