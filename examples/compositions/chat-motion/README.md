# Chat motion gallery

A self-contained Atelier composition with 42 previews in six groups. It uses example data and the app's UI components. Buttons within each scene illustrate the action. The controls around the scene select an example, play it, scrub through the frames or slow playback to 0.4×. With reduced motion enabled the player opens on the final frame and offers Before and After.

Build from the repository root after `npm run build` has produced the app's styles.

```sh
node examples/compositions/chat-motion/build.mjs /tmp/chat-motion.json
atelier tool present artifact --file /tmp/chat-motion.json
```

The workbench implements all 42 interactions independently of the gallery. It shares animation helpers in `src/lib/interaction-motion.ts` and chat styles in `src/workbench/chat-motion.module.css`. The app never loads the composition player.

## Adding motion to the workbench

Apply the final UI state immediately. Keep feedback local to the item the user changed.

- For direct actions, reuse `reveal`, `accent`, or `animateAction` and the durations in `interaction-motion.ts`. Use `useMotionChange` for a state transition on the same item. Initial loads and restored history should stay still.
- For a reorder, call the function returned by `useListMotion` before changing the order. For a removal, call `prepareExit` while the element is mounted and play the returned function only on success.
- For a chat action that waits on the server, call `motion.expect` with the item ID. Cancel the returned request on failure. Use `useArrival` at the destination to consume the effect once. Keep CSS keyframes in the motion module under the reduced motion media query.
- For images, use `useThumbnailSource` and `useImageMotion` in `image-motion.ts`. Let pointer and wheel input interrupt movement. For restored text, call `expectInsertion` on the composer so existing text stays still.

Check rapid repeats, cancellation, switching chats and reduced motion in Chrome. Judge recordings at normal speed and measure frame timing in a separate run with recording off.
