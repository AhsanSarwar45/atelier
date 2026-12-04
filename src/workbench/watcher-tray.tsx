'use client';

/**
 * The watcher tray (docs/designs/watchers-and-topics.md §5): the notes that
 * wait for this chat, drawn above the message input as the queued messages
 * are. Each note goes in with the chat's next message; until then it can be
 * dismissed, with the reason it is wrong or not needed, so the watcher does
 * not raise it again without new evidence.
 */

import { useCallback, useEffect, useState } from 'react';

import { Eye, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Textarea } from '@/components/ui/textarea';
import { request } from '@/lib/api';

export type TrayNote = {
  id: number;
  /** The name of the watcher that raised it. */
  watcher: string;
  text: string;
  /** The line of the chat it is about, when it quotes one. */
  quote: string | null;
  /** The chat it is about, when not this one. */
  about: string | null;
};

function TrayItem({ note, onDismiss }: { note: TrayNote; onDismiss: (id: number, reason: string) => void }) {
  const [asking, setAsking] = useState(false);
  const [reason, setReason] = useState('');
  const given = reason.trim();
  return (
    <li aria-label={note.watcher} data-testid="watcher-tray-note" className="flex min-w-0 flex-col gap-1 px-3 py-2">
      <div className="flex min-w-0 items-start gap-2">
        <Eye className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="text-[11px] font-medium text-muted-foreground">{note.watcher}</span>
          <p className="min-w-0 break-words text-sm">{note.text}</p>
          {note.quote && <q className="min-w-0 truncate font-mono text-[11px] text-muted-foreground">{note.quote}</q>}
        </div>
        {!asking && (
          <Button variant="ghost" size="xs" onClick={() => setAsking(true)}>
            Dismiss
          </Button>
        )}
      </div>
      {asking && (
        <form
          className="flex min-w-0 flex-col gap-1.5 pl-5.5"
          onSubmit={(event) => {
            event.preventDefault();
            if (given) onDismiss(note.id, given);
          }}
        >
          <Textarea
            aria-label="Reason"
            placeholder="Why the note is wrong or not needed"
            rows={2}
            autoFocus
            value={reason}
            onChange={(event) => setReason(event.target.value)}
            className="min-h-0 text-sm"
          />
          <div className="flex items-center gap-1.5">
            <Button type="submit" size="xs" disabled={!given}>
              Dismiss note
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="xs"
              onClick={() => {
                setAsking(false);
                setReason('');
              }}
            >
              <X className="size-3" aria-hidden="true" />
              Cancel
            </Button>
          </div>
        </form>
      )}
    </li>
  );
}

export function WatcherTray({ notes, onDismiss }: { notes: TrayNote[]; onDismiss: (id: number, reason: string) => void }) {
  if (notes.length === 0) return null;
  return (
    <Panel role="region" aria-label="Watcher notes" inset="none" data-testid="watcher-tray" className="mx-auto mb-2 w-full min-w-0">
      <ul className="flex min-w-0 flex-col divide-y divide-border/60">
        {notes.map((note) => (
          <TrayItem key={note.id} note={note} onDismiss={onDismiss} />
        ))}
      </ul>
    </Panel>
  );
}

type WaitingNote = { id: number; watcher: string; watcherName?: string; text: string; body?: string; quote?: string | null; about?: string | null };

async function ask<T>(body: Record<string, unknown>): Promise<T | null> {
  try {
    const res = await request('/api/workbench/watchers', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

/** The notes waiting for chat `sessionId`, read every five seconds. */
export function WatcherTrayPanel({ sessionId }: { sessionId: string }) {
  const [notes, setNotes] = useState<TrayNote[]>([]);

  const load = useCallback(async () => {
    const answer = await ask<{ notes: WaitingNote[] }>({ action: 'notes', session: sessionId });
    // A failed read keeps what was read.
    if (!answer) return;
    setNotes(
      (answer.notes ?? []).map((note) => ({
        id: note.id,
        watcher: note.watcherName || note.watcher,
        // The words alone: the name and quote are drawn beside them.
        text: note.body || note.text,
        quote: note.quote ?? null,
        about: note.about && note.about !== sessionId ? note.about : null,
      })),
    );
  }, [sessionId]);

  useEffect(() => {
    setNotes([]);
    if (!sessionId) return;
    void load();
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [sessionId, load]);

  const dismiss = useCallback(
    async (id: number, reason: string) => {
      // Gone from the tray at once; the read after puts it back if the dismiss failed.
      setNotes((was) => was.filter((note) => note.id !== id));
      await ask({ action: 'dismiss', session: sessionId, note: id, reason });
      await load();
    },
    [sessionId, load],
  );

  return <WatcherTray notes={notes} onDismiss={(id, reason) => void dismiss(id, reason)} />;
}
