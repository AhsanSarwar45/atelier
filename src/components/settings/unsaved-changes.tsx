/**
 * Unsaved text on a settings screen, and the question asked before it is lost
 * (lib/unsaved.ts).
 *
 * An editor calls `useUnsavedChanges(dirty, reset)`. While any editor is
 * dirty, leaving it asks first, however the user leaves. Going to another
 * address asks by itself. An editor or a tab that closes without one goes
 * through `useConfirmDiscard`.
 *
 * Its questions are about one settings page only. A window has one of those,
 * except for a chat, which can have several in its transcript: each is in its
 * own `UnsavedChanges`.
 */
'use client';

import { createContext, useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';

import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { confirmLoss, dialogDrawn, noEditors, screenEditors } from '@/lib/unsaved';

const EditorsContext = createContext(screenEditors);

/** The questions of the settings page this is on. */
export function useConfirmDiscard() {
  const editors = useContext(EditorsContext);
  return useMemo(
    () => ({
      /** Runs `then` at once when nothing is unsaved, else after the user chooses Discard. */
      confirmLeave: (then: () => void) => confirmLoss(then, 'page', editors),
      /** The same, for closing an editor or a tab: text marked `ofPage` is neither asked about nor discarded. */
      confirmClose: (then: () => void) => confirmLoss(then, 'editor', editors),
    }),
    [editors],
  );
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

/** The dialog of the settings page this is on. */
export function UnsavedChangesDialog() {
  const editors = useContext(EditorsContext);
  const [then, setThen] = useState<{ discard: () => void } | null>(null);
  useEffect(() => dialogDrawn(editors, (discard) => setThen({ discard })), [editors]);
  return (
    <ConfirmDialog
      open={then !== null}
      onOpenChange={() => setThen(null)}
      title="Discard changes?"
      description="Your changes will be lost."
      action="Discard"
      testIds={{ dialog: 'discard-changes' }}
      onConfirm={() => {
        setThen(null);
        then?.discard();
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
