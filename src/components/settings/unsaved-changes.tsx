/**
 * Unsaved text on a settings screen, and the question asked before it is lost.
 *
 * An editor calls `useUnsavedChanges(dirty, reset)`. While any editor is
 * dirty, leaving it asks first, however the user leaves: a section or tab, a
 * link, the browser's Back button, or closing the page. Navigation the app
 * starts itself goes through `useConfirmDiscard`.
 *
 * Its questions are about one settings page only. A window has one of those, except for
 * a chat, which can have several in its transcript: each is in its own
 * `UnsavedChanges`. Going to another screen asks about all of them.
 */
'use client';

import { createContext, useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';

import { ConfirmDialog } from '@/components/ui/confirm-dialog';

interface Unsaved {
  reset: () => void;
  /** The text belongs to the page, which keeps it while its tabs and editors open and close. */
  ofPage: boolean;
}

/** What is lost: the text of an editor on a page, of the page, or of every page in the window. */
type Losing = 'editor' | 'page' | 'window';
type Ask = (then: () => void, losing: Losing) => void;

/** The unsaved text of one settings page, by editor. */
interface Editors {
  unsaved: Map<string, Unsaved>;
  /** The dialogs drawn for the page, the newest last: it is the one that asks. */
  dialogs: Ask[];
}
const noEditors = (): Editors => ({ unsaved: new Map(), dialogs: [] });

const EditorsContext = createContext<Editors>(noEditors());

/** Every page with a dialog, and those dialogs in the order they were drawn. */
const drawn: { editors: Editors; ask: Ask }[] = [];

const lost = ({ unsaved }: Editors, losing: Losing) => [...unsaved].filter(([, { ofPage }]) => losing !== 'editor' || !ofPage);

const pagesOf = (editors: Editors, losing: Losing) => (losing === 'window' ? [...new Set(drawn.map((one) => one.editors))] : [editors]);

function discard(editors: Editors, losing: Losing) {
  for (const page of pagesOf(editors, losing)) {
    const gone = lost(page, losing);
    for (const [id] of gone) page.unsaved.delete(id);
    for (const [, { reset }] of gone) reset();
  }
}

/** The questions of the settings page this is on. */
export function useConfirmDiscard() {
  const editors = useContext(EditorsContext);
  return useMemo(() => {
    const confirm = (then: () => void, losing: Losing) => {
      const ask = editors.dialogs[editors.dialogs.length - 1];
      if (!ask || !pagesOf(editors, losing).some((page) => lost(page, losing).length > 0)) then();
      else ask(then, losing);
    };
    return {
      /** Runs `then` at once when nothing is unsaved, else after the user chooses Discard. */
      confirmLeave: (then: () => void) => confirm(then, 'page'),
      /** The same, for closing an editor or a tab: text marked `ofPage` is neither asked about nor discarded. */
      confirmClose: (then: () => void) => confirm(then, 'editor'),
      /** The same, for going to another screen. */
      confirmNavigate: (then: () => void) => confirm(then, 'window'),
    };
  }, [editors]);
}

/**
 * Marks an editor dirty. `reset` puts back what is saved. The returned
 * function clears the mark at once, for an editor that saves and then
 * navigates before it is drawn again.
 */
export function useUnsavedChanges(dirty: boolean, reset: () => void, { ofPage = false }: { ofPage?: boolean } = {}): () => void {
  const id = useId();
  const { unsaved } = useContext(EditorsContext);
  const latest = useRef(reset);
  latest.current = reset;
  useEffect(() => {
    if (!dirty) return;
    unsaved.set(id, { reset: () => latest.current(), ofPage });
    return () => {
      unsaved.delete(id);
    };
  }, [unsaved, dirty, id, ofPage]);
  return useCallback(() => {
    unsaved.delete(id);
  }, [unsaved, id]);
}

interface TraverseEvent extends Event {
  navigationType: string;
  destination: { key: string };
}
interface Navigation extends EventTarget {
  traverseTo(key: string): unknown;
}

/** The dialog, and the listeners for the ways out the app does not start itself. */
export function UnsavedChangesDialog() {
  const editors = useContext(EditorsContext);
  const [then, setThen] = useState<{ run: () => void; losing: Losing } | null>(null);

  useEffect(() => {
    const ask: Ask = (run, losing) => setThen({ run, losing });
    const one = { editors, ask };
    editors.dialogs.push(ask);
    drawn.push(one);
    // One dialog asks for the window.
    const asks = () => drawn[drawn.length - 1] === one && drawn.some((other) => other.editors.unsaved.size > 0);

    const unload = (event: BeforeUnloadEvent) => {
      if (!asks()) return;
      event.preventDefault();
      event.returnValue = '';
    };
    // In the capture phase, so it runs before the link's own handler.
    const click = (event: MouseEvent) => {
      if (!asks() || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>('a[href]') : null;
      if (!link || (link.target && link.target !== '_self') || link.hasAttribute('download') || link.getAttribute('href')?.startsWith('#')) return;
      event.preventDefault();
      event.stopPropagation();
      ask(() => link.click(), 'window');
    };
    // Browsers without the Navigation API do not ask on Back.
    const navigation = (window as unknown as { navigation?: Navigation }).navigation;
    const navigate = (event: Event) => {
      const { navigationType, cancelable, destination } = event as TraverseEvent;
      if (navigationType !== 'traverse' || !cancelable || !asks()) return;
      event.preventDefault();
      ask(() => void navigation?.traverseTo(destination.key), 'window');
    };
    window.addEventListener('beforeunload', unload);
    document.addEventListener('click', click, true);
    navigation?.addEventListener('navigate', navigate);
    return () => {
      editors.dialogs.splice(editors.dialogs.indexOf(ask), 1);
      drawn.splice(drawn.indexOf(one), 1);
      window.removeEventListener('beforeunload', unload);
      document.removeEventListener('click', click, true);
      navigation?.removeEventListener('navigate', navigate);
    };
  }, [editors]);

  return (
    <ConfirmDialog
      open={then !== null}
      onOpenChange={() => setThen(null)}
      title="Discard changes?"
      description="Your changes will be lost."
      action="Discard"
      testIds={{ dialog: 'discard-changes' }}
      onConfirm={() => {
        if (then) discard(editors, then.losing);
        setThen(null);
        then?.run();
      }}
    />
  );
}

/** A settings page beside others in the same window: what is typed on it is its own to ask about and to discard. */
export function UnsavedChanges({ children }: { children: ReactNode }) {
  const [editors] = useState(noEditors);
  return (
    <EditorsContext.Provider value={editors}>
      <UnsavedChangesDialog />
      {children}
    </EditorsContext.Provider>
  );
}
