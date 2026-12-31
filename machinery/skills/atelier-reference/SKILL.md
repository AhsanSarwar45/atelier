---
name: atelier-reference
description: Widgets, diagrams, media and proof.
---

# Presenter

- Image: PNG, JPEG, GIF or WebP, up to 25 MiB, as `--file FILE` or, from another
  Atelier tool, `--asset DIGEST.EXT`. Compare: `--before`/`--after` or
  `--before-asset`/`--after-asset`. Never invent an asset name or put a temporary
  path in widget JSON.
- Write source files in the project or a temporary directory. The presenter uploads
  its bytes to the running Atelier app, which keeps them in content-addressed
  storage: the image remains available after reload. Never write `ATELIER_DATA_DIR`
  or `presentation-media`, or request filesystem permission for them.

## Widgets

Read [choosing visuals](references/choosing-visuals.md) first. Inspect the rendered
result. Every widget needs `type`; `title` is optional. Strings are 1–200 characters.
Unknown fields are rejected.

- `metrics`: 1–6 values.
- `chart`: `bar` for categories, `line` for equally spaced trends. Units go in the
  title or series names.
- `progress`: 1–12 bounded values.
- `timeline`: 1–20 ordered events.
- `table`: 1–8 columns, at most 30 rows.
- `explainer`: a narrated diagram.
- `video`: `{"type":"video","src":"..."}`. Use `video` whenever showing video proof;
  never present video as a file link. `src` and optional `poster` must be an
  absolute local path or start with `http:`, `https:`, `data:video/`, `blob:` or
  `file:`.
- `image` and `image_compare` come only from the image commands.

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

- `flow`: branches, dependencies. `sequence`: ordered messages between actors.
  `cycle`: loops, retries. `layers`: stacks, boundary crossings.
- 2–12 nodes in reading order, 1–20 edges for real relationships, 1–12 steps naming
  their active nodes. Optional `evidence`: up to 12 of `label`, absolute `path`,
  optional `line`.
- Atelier assigns semantic accent colors automatically; labels carry the meaning. No
  HTML, JavaScript, remote code or data URLs.

```json
{"type":"explainer","layout":"flow","title":"Session recovery","summary":"Only missed events are replayed.","nodes":[{"id":"drop","label":"Connection drops"},{"id":"replay","label":"Replay"},{"id":"live","label":"Live again"}],"edges":[{"from":"drop","to":"replay","label":"reconnect"},{"from":"replay","to":"live","label":"caught up"}],"steps":[{"label":"Browser disconnects","active":["drop"]},{"label":"Missed events replay","active":["replay"]},{"label":"Streaming resumes","active":["live"]}]}
```

## Visual artifacts

For what no widget can carry. Pick the smallest kind:

- `mermaid` (Mermaid): standard diagrams.
- `flow` (React Flow): a large graph to pan, zoom or rearrange.
- `scene` (SVG playback): objects moving through named, narrated scenarios. Atelier
  supplies the controls.
- `render`: computed image buffers with parameters and pixel inspection. Read
  [rendering models](references/rendering-models.md).
- `mesh`: 3D geometry with meshlet culling. Read
  [mesh models](references/mesh-models.md).
- `composition`: a directed film made with Remotion and Three.js.
- `mockup`: a clickable interface that opens full-screen. Only when trying it answers
  a question.

Read [the contract](references/visual-artifacts.md), write the JSON to a file and run
`atelier tool present artifact --file FILE`. At most 1 MiB, `composition` 8 MiB. All
kinds but `composition` cannot contain JavaScript, HTML, style sheets or remote
resources. Artifacts render the same for the agents of every provider.
