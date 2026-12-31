/**
 * Text typed on a settings page and not saved, and the question before it is
 * lost: by a link, Back, closing the window, or a move the app makes itself.
 *
 * `lossOf` is the one rule for what going to an address loses. The app's own
 * moves ask through `useRouter` (hooks/use-router.ts) and `pushAddress`, and
 * the listeners here ask for the rest.
 */
import { whereFrom } from '@/lib/address';

interface Unsaved {
  /** Puts back what is saved. */
  reset: () => void;
  /** The text belongs to the page, which keeps it while its tabs and editors open and close. */
  ofPage: boolean;
}

/** What is lost: the text of an editor on a page, of the page, or of every page in the window. */
export type Losing = 'editor' | 'page' | 'window';

/** Shows the question. `discard` is what follows when the user chooses Discard. */
type Ask = (discard: () => void) => void;

/** The unsaved text of one settings page, by editor. */
export interface Editors {
  unsaved: Map<string, Unsaved>;
  /** The dialogs drawn for the page, the newest last: it is the one that asks. */
  dialogs: Ask[];
}
export const noEditors = (): Editors => ({ unsaved: new Map(), dialogs: [] });

/** Those of the settings screen. A settings page in a chat has its own. */
export const screenEditors = noEditors();

/** The pages in the window that can ask, one for each dialog. */
const drawn: Editors[] = [];

const textOf = ({ unsaved }: Editors, losing: Losing) => [...unsaved].filter(([, { ofPage }]) => losing !== 'editor' || !ofPage);

const pagesLosing = (losing: Losing, editors: Editors) =>
  (losing === 'window' ? [...new Set(drawn)] : [editors]).filter((page) => page.dialogs.length > 0 && textOf(page, losing).length > 0);

/** Runs `then` at once when nothing is lost, else after the user chooses Discard. */
export function confirmLoss(then: () => void, losing: Losing, editors: Editors = screenEditors): void {
  // A page with typed text asks: a chat takes other pages away as it scrolls.
  const [page] = pagesLosing(losing, editors);
  if (!page) return then();
  page.dialogs[page.dialogs.length - 1]!(() => {
    for (const one of pagesLosing(losing, editors)) {
      const gone = textOf(one, losing);
      for (const [id] of gone) one.unsaved.delete(id);
      for (const [, { reset }] of gone) reset();
    }
    then();
  });
}

/** What stays drawn between two addresses that have it in common. */
function screenOf({ pathname, search, searchParams }: URL): string {
  if (pathname === '/settings') return pathname;
  if (pathname !== '/project') return pathname + search;
  const { id, tab, chat } = whereFrom(searchParams);
  return JSON.stringify([id, tab, tab === 'chat' ? chat : null]);
}
const settingsPageOf = ({ pathname, searchParams }: URL) => searchParams.get(pathname === '/settings' ? 'section' : 'settings');

/** What going to `href` from here loses. */
function lossOf(href: string): Losing | null {
  const here = new URL(window.location.href);
  const to = new URL(href, here);
  // Another program opens it, and the page stays.
  if (!/^https?:$/.test(to.protocol)) return null;
  here.hash = to.hash = '';
  if (to.href === here.href) return null;
  if (to.origin !== here.origin || screenOf(to) !== screenOf(here)) return 'window';
  // Settings are drawn over a chat, which keeps what is typed in it.
  return settingsPageOf(to) === settingsPageOf(here) ? 'editor' : 'page';
}

/** Runs `go`, which opens `href`, at once when nothing typed is lost, else after the user chooses Discard. */
export function confirmMove(href: string, go: () => void): void {
  const losing = lossOf(href);
  // A settings page asks itself before it closes an editor: only it knows which.
  if (losing === null || losing === 'editor') go();
  else confirmLoss(go, losing);
}

/** Adds `href` to the history without asking the server for the page. `first` runs with it. */
export function pushAddress(href: string, first?: () => void): void {
  confirmMove(href, () => {
    first?.();
    // eslint-disable-next-line no-restricted-properties -- the one place that does
    window.history.pushState(null, '', href);
  });
}

/** Forgets all of it without a question: what it was about is deleted. */
export function forgetUnsaved(): void {
  for (const { unsaved } of drawn) unsaved.clear();
}

function unload(event: BeforeUnloadEvent) {
  if (!pagesLosing('window', screenEditors).length) return;
  event.preventDefault();
  event.returnValue = '';
}

/** In the capture phase, so it runs before the link's own handler. */
function click(event: MouseEvent) {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>('a[href]') : null;
  if (!link || (link.target && link.target !== '_self') || link.hasAttribute('download')) return;
  // It steps back, and its own handler asks about the address it goes to.
  if (link.hasAttribute('data-asks-itself')) return;
  const losing = lossOf(link.href);
  if (!losing || !pagesLosing(losing, screenEditors).length) return;
  event.preventDefault();
  event.stopPropagation();
  confirmLoss(() => link.click(), losing);
}

interface TraverseEvent extends Event {
  navigationType: string;
  destination: { key: string; url: string | null };
}
interface Navigation extends EventTarget {
  traverseTo(key: string): unknown;
}
/** Browsers without the Navigation API do not ask on Back. */
const navigation = () => (window as unknown as { navigation?: Navigation }).navigation;

function traverse(event: Event) {
  const { navigationType, cancelable, destination } = event as TraverseEvent;
  if (navigationType !== 'traverse' || !cancelable) return;
  const losing = destination.url ? lossOf(destination.url) : 'window';
  if (!losing || !pagesLosing(losing, screenEditors).length) return;
  event.preventDefault();
  confirmLoss(() => void navigation()?.traverseTo(destination.key), losing);
}

/** A page's dialog is drawn, and asks for it until the returned function is called. */
export function dialogDrawn(editors: Editors, ask: Ask): () => void {
  if (drawn.length === 0) {
    window.addEventListener('beforeunload', unload);
    document.addEventListener('click', click, true);
    navigation()?.addEventListener('navigate', traverse);
  }
  editors.dialogs.push(ask);
  drawn.push(editors);
  return () => {
    editors.dialogs.splice(editors.dialogs.indexOf(ask), 1);
    drawn.splice(drawn.indexOf(editors), 1);
    if (drawn.length > 0) return;
    window.removeEventListener('beforeunload', unload);
    document.removeEventListener('click', click, true);
    navigation()?.removeEventListener('navigate', traverse);
  };
}
