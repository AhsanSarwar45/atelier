# Chat motion gallery

A self-contained Atelier composition with 42 previews in six groups. It uses example data and the app's UI components. Buttons within each scene illustrate the action. The controls around the scene select an example, play it, scrub through the frames or slow playback to 0.4×. With reduced motion enabled the player opens on the final frame and offers Before and After.

Build from the repository root after `npm run build` has produced the app's styles.

```sh
node examples/compositions/chat-motion/build.mjs /tmp/chat-motion.json
atelier tool present artifact --file /tmp/chat-motion.json
```

The workbench implements all 42 interactions independently of the gallery. It shares animation helpers in `src/lib/interaction-motion.ts` and chat styles in `src/workbench/chat-motion.module.css`. The app never loads the composition player.
