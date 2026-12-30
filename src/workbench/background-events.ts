import type { WbpEvent } from './protocol';

// The live store also runs on screens that never open a transcript.
let receive: ((event: WbpEvent) => void) | undefined;

export function onBackgroundEvent(listener: (event: WbpEvent) => void) {
  receive = listener;
}

export function backgroundEvent(event: WbpEvent) {
  receive?.(event);
}
