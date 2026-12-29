/**
 * Unsaved text on a settings screen, and the question asked before it is lost.
 *
 * An editor calls `useUnsavedChanges(dirty, reset)`. While any editor is
 * dirty, leaving it asks first, however the user leaves: a section or tab, a
 * link, the browser's Back button, or closing the page. Navigation the app
 * starts itself goes through `confirmLeave`; closing one editor of a page that
 * stays open, through `confirmClose`, which leaves the page's own text alone.
 */
'use client';

import { useCallback, useEffect, useId, useRef, useState } from 'react';

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';

interface Unsaved {
  reset: () => void;
  /** The text belongs to the page, which keeps it while its tabs and editors open and close. */
  ofPage: boolean;
}
const unsaved = new Map<string, Unsaved>();

/** Everything that is lost by leaving the page, or by closing an editor on it. */
type Losing = 'page' | 'editor';
const lost = (losing: Losing) => [...unsaved].filter(([, { ofPage }]) => losing === 'page' || !ofPage);

type Ask = (then: () => void, losing: Losing) => void;
/** The mounted dialogs, the newest last: it is the one that asks. */
const dialogs: Ask[] = [];

export function hasUnsavedChanges(): boolean {
  return unsaved.size > 0;
}

function discard(losing: Losing) {
  const editors = lost(losing);
  for (const [id] of editors) unsaved.delete(id);
  for (const [, { reset }] of editors) reset();
}

function confirm(then: () => void, losing: Losing) {
  const ask = dialogs[dialogs.length - 1];
  if (!lost(losing).length || !ask) then();
  else ask(then, losing);
}

/** Runs `then` at once when nothing is unsaved, else after the user chooses Discard. */
export const confirmLeave = (then: () => void) => confirm(then, 'page');

/** The same, for closing an editor or a tab: text marked `ofPage` is neither asked about nor discarded. */
export const confirmClose = (then: () => void) => confirm(then, 'editor');

/**
 * Marks an editor dirty. `reset` puts back what is saved. The returned
 * function clears the mark at once, for an editor that saves and then
 * navigates before it is drawn again.
 */
export function useUnsavedChanges(dirty: boolean, reset: () => void, { ofPage = false }: { ofPage?: boolean } = {}): () => void {
  const id = useId();
  const latest = useRef(reset);
  latest.current = reset;
  useEffect(() => {
    if (!dirty) return;
    unsaved.set(id, { reset: () => latest.current(), ofPage });
    return () => {
      unsaved.delete(id);
    };
  }, [dirty, id, ofPage]);
  return useCallback(() => {
    unsaved.delete(id);
  }, [id]);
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
  const [then, setThen] = useState<{ run: () => void; losing: Losing } | null>(null);

  useEffect(() => {
    const ask: Ask = (run, losing) => setThen({ run, losing });
    dialogs.push(ask);

    const unload = (event: BeforeUnloadEvent) => {
      if (!hasUnsavedChanges()) return;
      event.preventDefault();
      event.returnValue = '';
    };
    // In the capture phase, so it runs before the link's own handler.
    const click = (event: MouseEvent) => {
      if (!hasUnsavedChanges() || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>('a[href]') : null;
      if (!link || (link.target && link.target !== '_self') || link.hasAttribute('download') || link.getAttribute('href')?.startsWith('#')) return;
      event.preventDefault();
      event.stopPropagation();
      ask(() => link.click(), 'page');
    };
    // Browsers without the Navigation API do not ask on Back.
    const navigation = (window as unknown as { navigation?: Navigation }).navigation;
    const navigate = (event: Event) => {
      const { navigationType, cancelable, destination } = event as TraverseEvent;
      if (navigationType !== 'traverse' || !cancelable || !hasUnsavedChanges()) return;
      event.preventDefault();
      ask(() => void navigation?.traverseTo(destination.key), 'page');
    };
    window.addEventListener('beforeunload', unload);
    document.addEventListener('click', click, true);
    navigation?.addEventListener('navigate', navigate);
    return () => {
      dialogs.splice(dialogs.indexOf(ask), 1);
      window.removeEventListener('beforeunload', unload);
      document.removeEventListener('click', click, true);
      navigation?.removeEventListener('navigate', navigate);
    };
  }, []);

  return (
    <AlertDialog open={then !== null} onOpenChange={(open) => !open && setThen(null)}>
      <AlertDialogContent data-testid="discard-changes">
        <AlertDialogTitle>Discard changes?</AlertDialogTitle>
        <AlertDialogDescription>Your changes will be lost.</AlertDialogDescription>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={() => {
              if (then) discard(then.losing);
              setThen(null);
              then?.run();
            }}
          >
            Discard
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
