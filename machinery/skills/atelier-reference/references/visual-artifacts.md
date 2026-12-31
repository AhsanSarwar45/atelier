# Visual artifact contract

One JSON object: `version: 1`, `kind`, `title`, optional `description`. Present it with
`atelier tool present artifact --file FILE`.

## Mermaid

`source`: any Mermaid syntax, at most 50,000 characters, strict security mode.

```json
{"version":1,"kind":"mermaid","title":"Request lifecycle","source":"sequenceDiagram\n  participant UI\n  participant API\n  participant Worker\n  UI->>API: Submit\n  API->>Worker: Queue\n  Worker-->>UI: Stream result"}
```

## Flow

2–100 nodes and at most 200 edges, unique IDs. `direction`: `RIGHT` or `DOWN`.
`editable` (default true) allows dragging. ELK places the nodes.

```json
{"version":1,"kind":"flow","title":"Release pipeline","direction":"RIGHT","editable":true,"nodes":[{"id":"source","label":"Source","detail":"Reviewed change","color":"#38bdf8"},{"id":"checks","label":"Checks","detail":"Build and test","color":"#f59e0b"},{"id":"release","label":"Release","color":"#22c55e"}],"edges":[{"id":"source-checks","from":"source","to":"checks","label":"commit","animated":true},{"id":"checks-release","from":"checks","to":"release","label":"green","animated":true}]}
```

## Scene

- `viewBox`: four numbers. `elements`: 1–200 of `rect`, `circle`, `ellipse`, `line`,
  `path`, `polygon`, `text`, each with a unique `id` and its attributes (`x`, `y`,
  `width`, `height`, `cx`, `cy`, `r`, `rx`, `ry`, `x1`, `y1`, `x2`, `y2`, `d`,
  `points`, `text`, `fill`, `stroke`, `strokeWidth`).
- `states`: 1–30 of `id`, `label`, `changes`, optional `detail` (1,000 characters) and
  `duration` (0–30 s into the state, default 1.5). A change names an `element` and
  sets `opacity`, `x`/`y` translation, `scale`, `rotate` or `pathLength`. Unchanged
  properties carry forward.
- Motion along a route: a `path` element, and `along` (its ID) with `progress` (0–1)
  in the change. Draw the moving object around (0,0). Do not combine it with `x`/`y`.
  Join routes at the same point.
- `scenarios`: optional, 1–12 of `id`, `label`, `steps` (state IDs in order). Each
  starts from the defaults.
- Playback starts paused, never loops, and stops for reduced motion. Do not draw
  controls.
- Label the route's ends. The first frame and every step must make sense while paused.
  No flashing.

```json
{"version":1,"kind":"scene","title":"A cache hit skips the database","description":"The white dot represents one request. Choose a scenario, then play or step through its route.","viewBox":[0,0,640,270],"elements":[{"id":"hit","type":"path","d":"M70 100 L270 100 L550 100","fill":"none","stroke":"#34d399","strokeWidth":3},{"id":"miss","type":"path","d":"M70 100 L270 100 L400 205 L550 100","fill":"none","stroke":"#fbbf24","strokeWidth":3},{"id":"client","type":"text","x":30,"y":65,"text":"Client","fill":"#cbd5e1"},{"id":"cache","type":"text","x":235,"y":65,"text":"Cache","fill":"#cbd5e1"},{"id":"database","type":"text","x":355,"y":240,"text":"Database","fill":"#cbd5e1"},{"id":"response","type":"text","x":510,"y":65,"text":"Response","fill":"#cbd5e1"},{"id":"skip","type":"text","x":345,"y":80,"text":"Saved result","fill":"#cbd5e1"},{"id":"legend","type":"text","x":25,"y":25,"text":"White dot = one request","fill":"#cbd5e1"},{"id":"request","type":"circle","cx":0,"cy":0,"r":9,"fill":"#ffffff","stroke":"#0f172a","strokeWidth":2}],"states":[{"id":"hit-start","label":"Request starts at the client","detail":"A usable response is already in the cache.","duration":2,"changes":[{"element":"request","along":"hit","progress":0}]},{"id":"hit-cache","label":"Check the cache","detail":"The cache contains the requested result.","duration":2,"changes":[{"element":"request","along":"hit","progress":0.4166666666666667}]},{"id":"hit-response","label":"Return the saved result","detail":"The database is skipped.","duration":2,"changes":[{"element":"request","along":"hit","progress":1}]},{"id":"miss-start","label":"Request starts at the client","detail":"There is no usable cached response.","duration":2,"changes":[{"element":"request","along":"miss","progress":0}]},{"id":"miss-cache","label":"Check the cache","detail":"The result is missing or expired.","duration":2,"changes":[{"element":"request","along":"miss","progress":0.358}]},{"id":"miss-query","label":"Fetch from the database","detail":"The request takes the longer route to fetch fresh data.","duration":2,"changes":[{"element":"request","along":"miss","progress":0.657}]},{"id":"miss-response","label":"Return the fresh result","detail":"The database was needed for this response.","duration":2,"changes":[{"element":"request","along":"miss","progress":1}]}],"scenarios":[{"id":"hit","label":"Cache hit","steps":["hit-start","hit-cache","hit-response"]},{"id":"miss","label":"Cache miss","steps":["miss-start","miss-cache","miss-query","miss-response"]}]}
```

```json
{"version":1,"kind":"scene","title":"A parcel follows the delivery route","description":"The orange dot is one parcel. Scrub the timeline to follow the curved route.","viewBox":[0,0,600,250],"elements":[{"id":"road","type":"path","d":"M60 180 C160 0 410 0 540 180","fill":"none","stroke":"#94a3b8","strokeWidth":3},{"id":"warehouse","type":"text","x":15,"y":215,"text":"Warehouse","fill":"#cbd5e1"},{"id":"delivery","type":"text","x":470,"y":215,"text":"Destination","fill":"#cbd5e1"},{"id":"legend","type":"text","x":20,"y":25,"text":"Orange dot = one parcel","fill":"#cbd5e1"},{"id":"request","type":"circle","cx":0,"cy":0,"r":10,"fill":"#fb923c"}],"states":[{"id":"packed","label":"Ready at the warehouse","detail":"The parcel has been packed.","duration":2,"changes":[{"element":"request","along":"road","progress":0}]},{"id":"transit","label":"Travel along the route","detail":"The parcel follows the road, including its curve.","duration":2,"changes":[{"element":"request","along":"road","progress":0.5}]},{"id":"delivered","label":"Arrive at the destination","detail":"Delivery is complete.","duration":2,"changes":[{"element":"request","along":"road","progress":1}]}]}
```

## Mockup

`screens`: 1–20, with `initialScreen`. `viewport`: 320–1920 by 240–1200. Components nest
to five levels: `heading`, `text`, `button`, `input`, `badge`, `card`, `stack`,
`divider`. `tone`: `primary`, `neutral`, `success`, `warning`. A button navigates to a
screen or toggles a component by ID. Include the important alternate state.

```json
{"version":1,"kind":"mockup","title":"Invite flow","initialScreen":"form","viewport":{"width":1200,"height":760},"screens":[{"id":"form","title":"Invite teammate","components":[{"id":"panel","type":"card","text":"Invite teammate","tone":"neutral","children":[{"id":"intro","type":"text","text":"They will receive access to this project."},{"id":"email","type":"input","label":"Email","placeholder":"teammate@example.com"},{"id":"send","type":"button","text":"Send invite","tone":"primary","action":{"type":"navigate","screen":"sent"}}]}]},{"id":"sent","title":"Invitation sent","components":[{"id":"success","type":"card","tone":"success","children":[{"id":"title","type":"heading","text":"Invitation sent"},{"id":"detail","type":"text","text":"The teammate can now join the project."},{"id":"again","type":"button","text":"Invite another","tone":"neutral","action":{"type":"navigate","screen":"form"}}]}]}]}
```

## Render and mesh

Read [rendering models](rendering-models.md) or [mesh models](mesh-models.md).

## Composition

Author with Remotion and Three.js; see
[`examples/compositions/README.md`](../../../../examples/compositions/README.md). From an
Atelier source checkout:

```sh
node scripts/compositions/build.mjs examples/compositions/meshlets.tsx /tmp/meshlets.json
atelier tool present artifact --file /tmp/meshlets.json
```

- The bundle has `title` (200 bytes), `width` (160–4096), `height` (90–4096), `html`,
  optional `description` (1,000 bytes). At most 8 MiB; larger films go in the video
  widget.
- `html` is self-contained: no remote imports, network, storage or popups.
- Derive every frame from Remotion's frame number, so pause and seek work. Keep labels
  attached to their objects. Watch it at normal speed in Chrome before presenting.
