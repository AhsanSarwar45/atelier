'use client';

/**
 * Whether this browser is on the server's own computer.
 *
 * "Open in editor" and "Reveal in file manager" start a program there. On any
 * other device, such as a phone, they would appear to do nothing.
 */
import { useEffect, useState } from 'react';

import { device } from '@/lib/api';

/** The answer, once there is one. A device does not change under a page. */
let known: boolean | null = null;

const LOOPBACK = new Set(['localhost', '127.0.0.1', '[::1]']);

/** The answer without asking the server, or null when only the server knows. */
function answered(): boolean | null {
  if (known === null && LOOPBACK.has(window.location.hostname)) known = true;
  return known;
}

/**
 * Calls back with the answer, at once when it is known. It is false when the
 * server does not answer, and the next call asks again.
 */
export function whenServerComputerKnown(then: (on: boolean) => void): void {
  const already = answered();
  if (already !== null) {
    then(already);
    return;
  }
  device.read().then(
    ({ serverComputer }) => {
      known = serverComputer;
      then(serverComputer);
    },
    () => then(false),
  );
}

/** False until the answer is known. */
export function useServerComputer(): boolean {
  const [on, setOn] = useState(known ?? false);
  useEffect(() => {
    let current = true;
    whenServerComputerKnown((answer) => { if (current) setOn(answer); });
    return () => { current = false; };
  }, []);
  return on;
}

/** For tests, which are several devices in one page. */
export function forgetServerComputer(): void {
  known = null;
}
