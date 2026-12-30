/**
 * The page's part in Android's text selection menu.
 *
 * Select all takes the message whose text is selected, in the app and in a
 * browser on a touch screen (`select-all.ts`).
 *
 * In the Android app, Android selects text and draws the handles and the menu
 * with Copy. The page adds Quote and Copy as Markdown to that menu: it tells the
 * app which of them the selected text allows, and does the one the user presses.
 * A browser has no such actions.
 */
import { isTouchScreen } from '@/hooks/use-touch-screen';
import { copyAndSay } from '@/lib/clipboard';
import { hearAndroidApp, insideAndroidApp, tellAndroidApp, type SelectionAction } from '@/workbench/android-app';
import { selectAllIn } from '@/workbench/select-all';

/** A part of the page whose selected text has actions, such as a message. */
export interface SelectionOwner {
  /** What Select all takes. */
  box: () => HTMLElement | null;
  /** Whether everything in `range` is in this part of the page. */
  selects: (range: Range) => boolean;
  /** The selected text as Markdown. */
  markdown: () => string;
  /** Puts text in the message input as a quote, where there is one. */
  quote?: (text: string) => void;
}

const owners = new Set<SelectionOwner>();
let stop: (() => void) | null = null;
/** What the app was last told, as text. */
let offered = '';

function ownerOfSelection(): SelectionOwner | undefined {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return undefined;
  const range = selection.getRangeAt(0);
  if (!range.toString().trim()) return undefined;
  return [...owners].find((owner) => owner.selects(range));
}

/** Runs for every step of a dragged handle, and tells the app only what changed. */
function offer(): void {
  const owner = ownerOfSelection();
  const actions: SelectionAction[] = !owner ? [] : owner.quote ? ['quote', 'copy-markdown'] : ['copy-markdown'];
  if (actions.join() === offered) return;
  offered = actions.join();
  tellAndroidApp({ type: 'selection', actions });
}

function act(action: SelectionAction): void {
  const owner = ownerOfSelection();
  const markdown = owner?.markdown();
  if (!owner || !markdown) return;
  // Android closes its menu when the selection is gone.
  window.getSelection()?.removeAllRanges();
  if (action === 'quote') owner.quote?.(markdown);
  else copyAndSay(markdown, 'Selection copied as Markdown');
}

/**
 * Select all asks the body before it takes the page. A selection made by
 * pressing on text asks the element with the text.
 */
function onSelectStart(event: Event): void {
  if (event.target !== document.body || !isTouchScreen()) return;
  const box = ownerOfSelection()?.box();
  if (!box) return;
  event.preventDefault();
  selectAllIn(box);
}

function start(): () => void {
  document.addEventListener('selectstart', onSelectStart);
  const stopOffering = insideAndroidApp() ? startOffering() : undefined;
  return () => {
    document.removeEventListener('selectstart', onSelectStart);
    stopOffering?.();
  };
}

function startOffering(): () => void {
  const deafen = hearAndroidApp((said) => { if (said.type === 'selection') act(said.action); });
  document.addEventListener('selectionchange', offer);
  return () => {
    deafen();
    document.removeEventListener('selectionchange', offer);
    offer();
  };
}

/** Keeps Select all to `owner` and offers its actions, for text selected in it, until the returned function is called. */
export function offerForSelection(owner: SelectionOwner): () => void {
  owners.add(owner);
  stop ??= start();
  return () => {
    owners.delete(owner);
    if (owners.size > 0) return;
    stop?.();
    stop = null;
  };
}
