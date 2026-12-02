'use client';

/**
 * The orchestrator side of worker chats in the chat's details
 * (docs/designs/orchestrator-workers.md, How it looks): an orchestrator lists
 * the workers it started, each opening its own chat, with one button that
 * stops them all; a worker links back to the chat that started it.
 *
 * Read from the same list the chat sidebar draws, so a worker is named the
 * same in both, and its state follows the live stream between reads.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import { useSearchParams } from 'next/navigation';

import { Clock, Cpu, Power, Square } from 'lucide-react';

import { addressWith } from '@/lib/address';
import { request } from '@/lib/api';
import { AgentCard, CardAction, CardActions, CardStat, GroupedCardList } from '@/workbench/agent-card';
import { canClose } from '@/workbench/chat-sidebar';
import { chatState, workingAsOne } from '@/workbench/chat-state';
import { CloseChatDialog } from '@/workbench/close-chat-dialog';
import { forHowLong } from '@/workbench/elapsed';
import { useLiveSessions } from '@/workbench/live';
import { modelName } from '@/workbench/model-mode-chips';
import type { RestoreRow, SessionState } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { useNow } from '@/workbench/subagent-panel';
import { sendCommand } from '@/workbench/use-session';

/** Mid-turn, as the server counts it (status::is_mid_turn). */
const MID_TURN: readonly SessionState[] = ['starting', 'thinking', 'streaming', 'running_tool', 'waiting_permission', 'compacting'];

/**
 * A worker whose process is closed: drawn behind the "asleep" toggle. A
 * stopped or failed worker keeps its process, and its memory, until it is
 * closed, so it stays in the list with the ones still loaded.
 */
const asleep = (row: RestoreRow) => row.state === 'dormant';

/** The project's chats, read once per chat opened and again when one of its workers changes. */
function useProjectRows(projectId: string, projectPath: string, sessionId: string, liveKey: string): RestoreRow[] {
  const [rows, setRows] = useState<RestoreRow[]>([]);
  useEffect(() => {
    if (!projectId || !sessionId) return;
    let current = true;
    const q = new URLSearchParams({ project: projectId, path: projectPath, local: '1' });
    request(`/api/workbench/restore?${q}`)
      .then(async (res) => {
        if (res.ok && current) setRows((await res.json()) as RestoreRow[]);
      })
      .catch(() => undefined);
    return () => {
      current = false;
    };
  }, [projectId, projectPath, sessionId, liveKey]);
  return rows;
}

export interface WorkerLinks {
  /** This chat's workers, newest first, when it is an orchestrator. */
  workers: RestoreRow[];
  /** The chat that started this one, when it is a worker. */
  orchestrator: RestoreRow | null;
}

/** Chat `sessionId`'s workers among `rows`: the chats it started, but not its watchers' own chats. */
export function workersOf(rows: RestoreRow[], sessionId: string): RestoreRow[] {
  return rows.filter((row) => row.parentSessionId === sessionId && row.sessionId !== sessionId && row.origin !== 'watcher');
}

export function useWorkerLinks(projectId: string, projectPath: string, sessionId: string): WorkerLinks {
  const live = useLiveSessions();
  // Asked again when a chat of this project starts, stops or stops working, so
  // a worker started a moment ago joins the list. Its working steps are drawn
  // from the live stream below and never ask (`workingAsOne`).
  const liveKey = useMemo(
    () => live.filter((one) => one.projectId === projectId).map((one) => `${one.id}:${workingAsOne(one.state)}`).join(','),
    [live, projectId],
  );
  const rows = useProjectRows(projectId, projectPath, sessionId, liveKey);
  return useMemo(() => {
    const byId = new Map(live.map((one) => [one.id, one]));
    // The live stream says what a worker is doing now, between reads of the list.
    const withLive = (row: RestoreRow): RestoreRow => {
      const one = row.sessionId ? byId.get(row.sessionId) : undefined;
      if (!one) return row;
      return {
        ...row,
        state: one.state,
        model: one.model ?? row.model,
        activity: one.activity,
        activityDetail: one.activityDetail ?? null,
        activityCall: one.activityCall ?? null,
        busySince: one.busySince,
      };
    };
    const self = rows.find((row) => row.sessionId === sessionId);
    const parent = self?.parentSessionId;
    return {
      workers: workersOf(rows, sessionId).map(withLive),
      orchestrator: (parent && rows.find((row) => row.sessionId === parent)) || null,
    };
  }, [rows, live, sessionId]);
}

/** A link to a chat on this screen: a real address, opened without a page load. */
function ChatLink({ id, onOpen, className, children }: { id: string; onOpen: (id: string) => void; className?: string; children: React.ReactNode }) {
  const params = useSearchParams();
  return (
    <a
      href={addressWith(new URLSearchParams(params.toString()), { tab: 'chat', chat: id, message: null })}
      onClick={(event) => {
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
        event.preventDefault();
        onOpen(id);
      }}
      className={className}
    >
      {children}
    </a>
  );
}

/** Stopping every worker still in a turn, and what went wrong if one would not stop. */
export function useStopWorkers(workers: RestoreRow[]) {
  const [stopping, setStopping] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const working = workers.filter((row) => MID_TURN.includes(row.state));
  const stop = useCallback(async () => {
    setStopping(true);
    setFailed(null);
    try {
      for (const row of working) {
        if (row.sessionId) await sendCommand({ type: 'session.stop', sessionId: row.sessionId });
      }
    } catch (error) {
      setFailed(error instanceof Error ? error.message : String(error));
    } finally {
      setStopping(false);
    }
  }, [working]);
  return { stop, canStop: working.length > 0 && !stopping, failed };
}

/** One worker, drawn as every agent beside the chat is: the shared card. */
function WorkerCard({ row, now, onOpen, onClose }: { row: RestoreRow; now: number; onOpen: (id: string) => void; onClose: (row: RestoreRow) => void }) {
  const id = row.sessionId!;
  const [stopping, setStopping] = useState(false);
  const since = row.busySince ? Date.parse(row.busySince) : null;
  const model = modelName(row.model ?? null);
  const working = MID_TURN.includes(row.state);
  const state = chatState({
    state: row.state,
    label: row.activity,
    detail: row.activityDetail || null,
    call: row.activityCall ?? null,
    since,
  });
  return (
    <AgentCard
      key={id}
      kind="worker"
      kindLabel="worker"
      icon={<ProviderIcon provider={row.provider} className="size-3.5" />}
      name={row.name}
      label={row.name}
      openLabel={`Open ${row.name}`}
      onOpen={() => onOpen(id)}
      quiet={asleep(row)}
      state={state}
      stats={
        <>
          {model && (
            <CardStat icon={Cpu} slot="agent-card-model" tip={row.model ?? undefined} shrink>
              {model}
            </CardStat>
          )}
          {working && since !== null && (
            <CardStat icon={Clock} slot="agent-card-for" tip="Working for">
              {forHowLong(Math.max(0, (now - since) / 1000))}
            </CardStat>
          )}
        </>
      }
      actions={
        working || canClose(row) ? (
          <CardActions>
            {working && (
              <CardAction
                label="Stop worker"
                icon={Square}
                disabled={stopping}
                onClick={() => {
                  setStopping(true);
                  void sendCommand({ type: 'session.stop', sessionId: id }).finally(() => setStopping(false));
                }}
              />
            )}
            {/* The chat list's own close: the process goes, the chat stays, asleep. */}
            {canClose(row) && <CardAction label="Close chat" icon={Power} testId="worker-close" onClick={() => onClose(row)} />}
          </CardActions>
        ) : undefined
      }
    />
  );
}

export function WorkersList({ workers, onOpen }: { workers: RestoreRow[]; onOpen: (id: string) => void }) {
  const live = workers.filter((row) => !asleep(row));
  const finished = workers.filter(asleep);
  const now = useNow(workers.some((row) => MID_TURN.includes(row.state)));
  const [closing, setClosing] = useState<RestoreRow | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  return (
    <>
      <GroupedCardList
        testId="workers-list"
        live={live}
        finished={finished}
        finishedWord="asleep"
        keyOf={(row) => row.sessionId!}
        draw={(row) => <WorkerCard key={row.sessionId} row={row} now={now} onOpen={onOpen} onClose={setClosing} />}
      />
      <CloseChatDialog
        chat={closing?.sessionId ? { sessionId: closing.sessionId, name: closing.name } : null}
        onCancel={() => setClosing(null)}
        onClosed={(failures) => {
          setClosing(null);
          setFailed(failures.length ? `Some items did not stop: ${failures.join('; ')}` : null);
        }}
      />
      {failed && (
        <p role="alert" data-testid="worker-close-error" className="text-[11px] text-red-500">
          {failed}
        </p>
      )}
    </>
  );
}

export function OrchestratorLink({ orchestrator, onOpen }: { orchestrator: RestoreRow; onOpen: (id: string) => void }) {
  return (
    <ChatLink
      id={orchestrator.sessionId!}
      onOpen={onOpen}
      className="flex min-w-0 items-center gap-2 rounded-md px-1.5 py-1 text-sm hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      <ProviderIcon provider={orchestrator.provider} />
      <span className="min-w-0 flex-1 truncate">Worker of {orchestrator.name}</span>
    </ChatLink>
  );
}
