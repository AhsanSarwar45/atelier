/**
 * Select all, kept to one message.
 *
 * The browser's Select all takes the whole page. On a phone it is an item of
 * the menu over text selected in a message, where it means that message.
 */
import { tellAndroidApp } from '@/workbench/android-app';

/** Drawn in a message without being its text (`message-menu.tsx`). */
const NOT_TEXT = '[data-message-stamp], button';
/** What answers a press by itself. */
const PRESSABLE = 'a, summary, [role="button"], [tabindex]';
/** How far a press may land from where the app was asked to make it, in pixels. */
const NEAR = 4;
/** How long the app has to make the press, in milliseconds. */
const PRESS_WITHIN = 1_000;

function textIn(box: HTMLElement): Text[] {
  const walker = document.createTreeWalker(box, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) => (node.textContent?.trim() && !node.parentElement?.closest(NOT_TEXT) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT),
  });
  const found: Text[] = [];
  while (walker.nextNode()) found.push(walker.currentNode as Text);
  return found;
}

interface Point { x: number; y: number }

/** A point on text that is on the screen, away from links where there is other text. */
function pointOn(texts: Text[]): Point | null {
  let onPressable: Point | null = null;
  for (const text of texts) {
    const range = document.createRange();
    range.selectNodeContents(text);
    for (const line of Array.from(range.getClientRects())) {
      const point = { x: line.left + line.width / 2, y: line.top + line.height / 2 };
      // Null off the screen, and another element where something covers the text.
      if (document.elementFromPoint(point.x, point.y) !== text.parentElement) continue;
      if (!text.parentElement?.closest(PRESSABLE)) return point;
      onPressable ??= point;
    }
  }
  return onPressable;
}

/** Keeps the next press at `point` from the page. The browser still answers it. */
function keepFromPage(point: Point): void {
  const events = ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click'] as const;
  const keep = (event: MouseEvent) => {
    if (Math.abs(event.clientX - point.x) > NEAR || Math.abs(event.clientY - point.y) > NEAR) return;
    event.stopImmediatePropagation();
    // The browser shows the handles on `mousedown`, and would clear the
    // selection on `mouseup` and follow a link on `click`.
    if (event.type === 'mouseup' || event.type === 'click') event.preventDefault();
    if (event.type === 'click') stop();
  };
  const stop = () => {
    clearTimeout(late);
    events.forEach((name) => window.removeEventListener(name, keep, true));
  };
  const late = setTimeout(stop, PRESS_WITHIN);
  events.forEach((name) => window.addEventListener(name, keep, true));
}

/**
 * Selects the text of `box`, with Android's handles and menu.
 *
 * Android hides both when a page changes the selection, and shows them again
 * when selected text is tapped. A page cannot make that tap, so the app does.
 * In a browser the tap is left to the user.
 */
export function selectAllIn(box: HTMLElement): void {
  const texts = textIn(box);
  const first = texts[0];
  const last = texts.at(-1);
  const selection = window.getSelection();
  if (!first || !last || !selection) return;
  const all = document.createRange();
  all.setStart(first, 0);
  all.setEnd(last, last.length);
  // Selected already, and the handles and the menu are there.
  if (selection.rangeCount > 0 && selection.getRangeAt(0).toString().trim() === all.toString().trim()) return;
  selection.setBaseAndExtent(first, 0, last, last.length);

  // The frame without handles has to be drawn first, or it closes the new menu.
  requestAnimationFrame(() => requestAnimationFrame(() => {
    const point = pointOn(texts);
    const seen = window.visualViewport;
    if (!point || !seen) return;
    const tap = { x: (point.x - seen.offsetLeft) / seen.width, y: (point.y - seen.offsetTop) / seen.height };
    if (tap.x < 0 || tap.x > 1 || tap.y < 0 || tap.y > 1) return;
    if (tellAndroidApp({ type: 'tap', ...tap })) keepFromPage(point);
  }));
}
