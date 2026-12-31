# Screen-check

Captures an app that is already running. It never starts or changes one.

- Web page: `atelier tool screen-check capture --recipe FILE`.
- Native window: list with `atelier tool screen-check windows`, bring it to the front
  uncovered, then `capture --window-id ID`. Never guess a window, capture a whole
  display, dismiss privacy prompts or change capture permissions.
- An existing screenshot: `capture --target FILE`.
- One frame against one expectation: `atelier tool screen-check check`, same flags. It
  returns `INDETERMINATE`; judge it: `PASS` visibly met, `FAIL` visibly contradicted. A
  capture error is a tool failure, not a `FAIL`.
- Two images: `atelier tool screen-check compare --before FILE --after FILE`.
- Show a result: pass `captures[].asset` to `atelier tool present image --asset` or
  `present compare --before-asset … --after-asset …`.

## Browser recipes

Fields: `url`, `timeout_ms` (30000), `device` or `viewport` (`{width, height}`), `locale`,
`timezone`, `theme`, `auth`, `actions`, `settle`, `capture`. Anything else is rejected.

```json
{
  "url": "http://127.0.0.1:4173/login",
  "device": "mobile",
  "auth": { "storage_state": "state.json" },
  "actions": [
    { "action": "fill", "selector": "#email", "value": "person@example.test" },
    { "action": "click", "selector": "button[type=submit]" },
    { "action": "wait_for_text", "text": "Dashboard" }
  ],
  "settle": { "selector": "[data-testid=ready]", "text": "Complete" },
  "capture": { "mode": "element", "selector": "main" }
}
```

- Keep the recipe, storage state and uploads in one private temporary directory; other
  paths are refused.
- `auth`: `storage_state`, `headers` or `http_credentials`. Secrets stay in these files,
  never in an argument or reply.
- `actions`: `goto`, `click`, `fill`, `type`, `press`, `select`, `check`, `uncheck`,
  `hover`, `upload`, `wait`, `wait_for`, `wait_for_text`. Select by accessible name or test
  ID.
- `settle`: `selector` and `text` wait for the app. It already waits for load, network,
  fonts, images, motion and two identical frames; change `network_idle_ms`,
  `layout_stable_ms` or `matching_frames` only when that cannot work.
  `disable_animations: false` only when the animation is the evidence.
- `capture.mode`: `viewport` (default), `full_page`, `element` with `selector`, `clip` with
  `clip: {x, y, width, height}`.
- `device`: `desktop`, `tablet`, `mobile`; not with `viewport`. `locale` and `timezone`
  default to `en-US` and `UTC`.

## Results

- Browser captures report the final URL, console and network failures, DOM text and an
  accessibility outline. Text from `check` and `compare` is `source=vision`; never present
  it as DOM text.
- A PNG compare reports changed pixels, a ratio and a diff asset. Other formats or sizes
  are marked unaligned.
