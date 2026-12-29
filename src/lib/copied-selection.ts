/**
 * What a copy of selected text in a message carries.
 *
 * The page draws a message with parts of its own: a chip's label, a link's
 * icon, a code block's Copy button, class names. A copy carries the message
 * instead: a chip as it was written, and only the markup another app can use.
 */
import { drawnToPlain } from '@/lib/markdown-html';

/** The attributes a copy's HTML keeps: what a link, image or table means. */
const KEPT_ATTRIBUTES = new Set(['href', 'src', 'alt', 'title', 'start', 'colspan', 'rowspan']);

/** The selected part of a message, without the page's own markup. */
export function selectedContents(ranges: Range[]): HTMLElement {
  const copied = document.createElement('div');
  for (const range of ranges) copied.append(range.cloneContents());
  // A chip stands for what was written (`markdown-body.tsx`, `copyWritten`).
  // A button, and an icon drawn for looks — a link's globe or site mark — are
  // the page's, not the message's.
  copied.querySelectorAll('[data-copy]').forEach((chip) => chip.replaceWith(chip.getAttribute('data-copy') ?? ''));
  copied.querySelectorAll('button, [aria-hidden="true"], [data-message-stamp]').forEach((drawnForLooks) => drawnForLooks.remove());
  // What the page styles itself with means nothing in another app's paste.
  for (const element of copied.querySelectorAll('*')) {
    for (const { name } of Array.from(element.attributes)) {
      if (!KEPT_ATTRIBUTES.has(name)) element.removeAttribute(name);
    }
  }
  return copied;
}

/**
 * The selection for a copy made on a phone: each link's address in the plain
 * text as well as in the HTML, for an app that pastes only the plain text.
 * Null when the selection holds no link or chip, and the browser's own copy is
 * already right.
 */
export function selectionWithAddresses(ranges: Range[]): { text: string; html: string } | null {
  if (!ranges.some((range) => range.cloneContents().querySelector('a[href], [data-copy]'))) return null;
  const contents = selectedContents(ranges);
  // Part of a code block is cloned without the `pre` that keeps its lines.
  const inCode = ranges.every((range) => {
    const around = range.commonAncestorContainer;
    return Boolean((around instanceof Element ? around : around.parentElement)?.closest('pre'));
  });
  if (inCode) {
    const block = document.createElement('pre');
    block.append(...contents.childNodes);
    contents.append(block);
  }
  return { text: drawnToPlain(contents), html: contents.innerHTML };
}
