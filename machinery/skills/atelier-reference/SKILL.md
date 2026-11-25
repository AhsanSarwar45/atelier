---
name: atelier-reference
description: Detail behind the presenter. Read before writing widget, explainer or artifact JSON.
---

# Atelier reference

## Presenter details

If another Atelier tool already returned the image as an asset, pass
`--asset DIGEST.EXT` instead of `--file`. For compare, use `--before-asset` and
`--after-asset`. Each side takes a file or an asset, never both.

Images must be PNG, JPEG, GIF or WebP, up to 25 MiB. Never invent an asset name
or put a temporary path in widget JSON.

Write source files in the project or a temporary directory; you need only
read access. The presenter uploads its bytes to the running Atelier app. The
app validates them, writes them to the one durable media directory every copy
of Atelier on the computer reads, and returns the block. Because it is
content-addressed storage, the image remains available after reload, even from
a worktree's copy of the app. You must never create or write
`ATELIER_DATA_DIR` or `presentation-media`, set a media-directory variable, or
request provider-specific filesystem permission.

## Widgets

Before composing a visual, read [choosing visuals](references/choosing-visuals.md).
It maps reader questions to widgets, explains when to avoid animation, and
provides worked examples. The contract below defines valid input, not good
visual design. Inspect the rendered result as well as validating the JSON.

Every widget needs `type`; `title` is optional. Displayed strings must be 1–200
characters. Unknown fields are rejected.

- `metrics`: 1–6 values accepted; use 2–4 related headline values in practice.
- `chart`: `bar` for categories, `line` for trends. Set series colors only when
  a stable domain color matters. Include units in series names or the title.
  Line observations are equally spaced; irregular dates need a table or plot.
- `progress`: 1–12 bounded values.
- `timeline`: 1–20 ordered events that need no playback.
- `table`: exact side-by-side facts; 1–8 columns, at most 30 rows.
- `explainer`: when motion or relationships carry the meaning (see below).
- `video`: `{"type":"video","src":"..."}`. Use `video` whenever showing video
  proof, and never present video as a file link. `src` and optional `poster`
  must be an absolute local path or start with `http:`, `https:`,
  `data:video/`, `blob:` or `file:`.
- `image` and `image_compare` come only from the image commands.

Valid inputs:

```json
{"type":"metrics","title":"Health","items":[{"label":"Latency","value":"42 ms","detail":"Improved by 8 ms","trend":"down"}]}
```

```json
{"type":"chart","chart":"bar","title":"Requests","series":[{"name":"Web","color":"#38bdf8"},{"name":"API","color":"#f59e0b"}],"data":[{"label":"Mon","values":[12,8]},{"label":"Tue","values":[18,11]}]}
```

```json
{"type":"progress","items":[{"label":"Tests","value":8,"max":10,"detail":"8 of 10"}]}
```

```json
{"type":"timeline","items":[{"label":"Built","status":"done"},{"label":"Review","status":"current"},{"label":"Release","status":"next"}]}
```

```json
{"type":"table","columns":["Choice","Cost"],"rows":[["A","$2"],["B","$3"]]}
```

### Explainers

An explainer is a small narrated diagram that plays through steps. Pick the
layout from the relationship:

- `flow`: branches, dependencies, pipelines.
- `sequence`: ordered messages or calls between actors.
- `cycle`: feedback loops, retries, lifecycles.
- `layers`: stacks, hierarchy, containment, boundary crossings.

Use 2–12 nodes, in reading, actor, cycle or layer order. Use 1–20 edges, only
for real relationships. Use 1–12 steps; each step lists the nodes it activates.
Optional `evidence` holds at most 12 items of `label`, absolute `path` and
optional positive `line`. Atelier assigns semantic accent colors automatically, so labels
must carry the meaning without color. Show uncertainty in prose, never as a
drawn relationship. Never include HTML, JavaScript, remote code, executable
instructions or data URLs.

```json
{"type":"explainer","layout":"flow","title":"Session recovery","summary":"Only missed events are replayed.","nodes":[{"id":"drop","label":"Connection drops"},{"id":"replay","label":"Replay"},{"id":"live","label":"Live again"}],"edges":[{"from":"drop","to":"replay","label":"reconnect"},{"from":"replay","to":"live","label":"caught up"}],"steps":[{"label":"Browser disconnects","active":["drop"]},{"label":"Missed events replay","active":["replay"]},{"label":"Streaming resumes","active":["live"]}]}
```

## Visual artifacts

Use an artifact when no widget can carry the idea. Pick the smallest kind:

- `mermaid` (Mermaid): standard diagrams such as flowchart, sequence, state,
  class, entity, architecture, timeline, journey, Gantt or mind map. Fastest and
  most compact.
- `flow` (React Flow, laid out by ELK): a large graph the reader pans, zooms or
  rearranges, such as dependencies, service maps or pipelines.
- `scene` (SVG playback with reduced-motion support): a vector illustration
  with named scenarios, narrated steps, and objects following paths. Use it when
  movement explains an algorithm or data flow. Atelier supplies Play/Pause,
  Replay, a scenario selector and timeline; do not draw your own controls.
- `render`: computed image buffers with synchronized comparison panes, parameter
  controls, shared pixel inspection, and a frame timeline. Use for numerical
  rendering explanations; read [rendering models](references/rendering-models.md)
  and its complete examples. It evaluates bounded expressions, not code.
- `mesh`: indexed 3D geometry with selectable meshlets, an orbitable overview,
  a synchronized camera view, and computed frustum/normal-cone culling. Use when
  actual geometry and viewpoint explain rejection; read [mesh models](references/mesh-models.md)
  and its torus and folded-facade examples.
- `composition`: a directed explanation with staged reveals, camera shots,
  attached labels and synchronized captions or audio. Author with Remotion and
  Three.js, then bundle a self-contained player; read the composition section
  of [the artifact contract](references/visual-artifacts.md). Keep `mesh` and
  `render` for exploration rather than forcing them into a film.
- `mockup`: a clickable product idea with real inputs, buttons, cards, screens
  and toggles. It works inline and opens full-screen. Use it only when trying
  the interaction answers a real design or workflow question.

A small narrated explanation stays an `explainer`.

Before writing one, read [the visual artifact contract](references/visual-artifacts.md)
for its schema and a validated example. Write the JSON to a file and run
`atelier tool present artifact --file FILE`. Declarative artifacts cannot contain
JavaScript, HTML, arbitrary style sheets, remote resources or package imports.
The separate `composition` kind contains bundled HTML and JavaScript, executed
only inside an isolated iframe, with an 8 MiB file limit. Other artifacts stay
limited to 1 MiB. Unknown fields and broken references are rejected. The
libraries are built into Atelier, so an artifact renders the same for Codex,
Claude, and other shell-capable agents.
