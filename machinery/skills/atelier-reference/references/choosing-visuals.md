# Choosing visuals

One question, one visual. State the answer in the surrounding prose.

## Selection

| Question | Use | Not |
|---|---|---|
| One fact | Prose | A metric card |
| Headline measures | `metrics`, 2–4 values | Numbers without units |
| Which category is larger | `chart` / `bar`, sorted by value | A line between categories |
| Change over time | `chart` / `line`, equally spaced | Irregular dates: use a table or a plot |
| Exact differences between options | `table` | A chart of mixed units or invented scores |
| Part of a known total | `progress` | A percentage without a denominator |
| What happened, what is next | `timeline` | Playback of a list |
| What causes or depends on what | `explainer` / `flow` | Arrows meaning "mentioned next" |
| Who sends what to whom | `explainer` / `sequence`, nodes are actors | Events as nodes |
| What returns to its start | `explainer` / `cycle` with the return edge | A process that ends |
| Which boundary is crossed | `explainer` / `layers` | Nesting: use Mermaid |
| A whole dependency graph | Mermaid, or a `flow` artifact when large | Twelve cards in a chat |
| Where an object moves | `scene` | Decorative motion |
| How a parameter changes pixels | `render` (`rendering-models.md`) | Painted approximations |
| Which triangle clusters a camera rejects | `mesh` (`mesh-models.md`) | Painted visibility |
| A process that needs guiding | `composition` | A wall of text |
| Would this interaction work | `mockup` | A production implementation |
| What the running UI did | Image, compare or video | A diagram |
| Distribution, correlation, map | A plot image from a plotting tool | The bar or line schema |

## Composition

- Title: the finding, with units and time window. Mark illustrative data. Never invent
  data. Put sources and uncertainty in prose.
- Aim for 3–6 categories or nodes, 1–2 series, 3–5 steps. Split a crowded visual.
- Short names. Name edges with verbs or conditions. Color never replaces a label.
- One change per step. `active` highlights nodes, not edges.
- Motion only when the transition carries information. Every paused step must make
  sense alone.
- Inspect the result in a narrow chat, with long labels, at every step.

## Examples

```json
{"type":"chart","chart":"bar","title":"Illustrative response-time change (ms)","series":[{"name":"Change (ms)"}],"data":[{"label":"Cached","values":[-40]},{"label":"Uncached","values":[20]},{"label":"Unchanged","values":[0]}]}
```

```json
{"type":"explainer","layout":"sequence","title":"Recovery sends only missed events","summary":"Illustrative protocol: the browser supplies its last event number.","nodes":[{"id":"browser","label":"Browser"},{"id":"server","label":"Server"},{"id":"log","label":"Event log"}],"edges":[{"from":"browser","to":"server","label":"Resume after event 42"},{"from":"server","to":"log","label":"Read events after 42"},{"from":"log","to":"server","label":"Return missed events"},{"from":"server","to":"browser","label":"Replay, then stream live"}],"steps":[{"label":"Browser reconnects","detail":"Its last event number tells the server where to resume.","active":["browser"]},{"label":"Server reads the gap","detail":"The event log supplies only events the browser has not seen.","active":["server","log"]},{"label":"Browser returns to live delivery","detail":"Replay fills the gap before new events arrive.","active":["browser","server"]}]}
```

```json
{"type":"explainer","layout":"cycle","title":"Retries wait before another attempt","summary":"Illustrative retry policy. Success exits; failure waits before retrying.","nodes":[{"id":"attempt","label":"Send request"},{"id":"check","label":"Check response"},{"id":"wait","label":"Wait"}],"edges":[{"from":"attempt","to":"check","label":"Response arrives"},{"from":"check","to":"wait","label":"Temporary failure"},{"from":"wait","to":"attempt","label":"Delay expires"}],"steps":[{"label":"Send and check","detail":"A successful response finishes the operation.","active":["attempt","check"]},{"label":"Wait after a temporary failure","detail":"The delay prevents immediate repeated requests.","active":["wait"]},{"label":"Try again after the delay","detail":"Only the retry path returns to the start.","active":["wait","attempt"]}]}
```
