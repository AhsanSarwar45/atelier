/**
 * One subagent's own conversation, opened from its row
 * (docs/agent-workbench.md §8.2.7).
 *
 * Every event a subagent produced carries the call that started it. The
 * newest bounded page is read by that canonical parent, older pages are fetched
 * only at the top, and live rows still arrive through the parent chat stream.
 * No provider has a private transcript implementation and nothing depends on
 * this browser having watched the subagent at the time.
 *
 * It opens over the conversation rather than inside the column it was clicked
 * in. The column is 288px because it holds chips; a conversation read at that
 * width is a column of two words per line.
 *
 * The chat's own kind switches are deliberately not applied. A reader who has
 * turned commands off in the conversation has disabled them in the
 * conversation; this pane is opened to see everything one agent did, and a
 * pane that silently hid half of it would be worse than no pane.
 */
'use client';

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type RefObject } from 'react';

import dynamic from 'next/dynamic';

import { ArrowLeft, Clock, Coins, Gauge, X } from 'lucide-react';

import type { Mentions } from '@/components/markdown-body';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Overlay, overlayPanel } from '@/components/ui/overlay';
import { Panel } from '@/components/ui/panel';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';
import { commandRun } from '@/workbench/command-run';
import { ComposerEditor, ComposerFrame, SendButton, type ComposerHandle } from '@/workbench/composer-editor';
import type { SubagentRow, TranscriptItem } from '@/workbench/fold';
import { ImageMenuArea } from '@/workbench/image-menu';
import { withPresented } from '@/workbench/presented';
import type { AgentControl, Provider } from '@/workbench/protocol';
import { ProviderCannot } from '@/workbench/provider-cannot';
import { useModelName } from '@/workbench/providers';
import { AgentSteering, effortNamed, forHowLong, isOver, isWorkflow, kindNamed, KINDS, liveSeconds, spend, STATES, steerable, typeNamed, useNow } from '@/workbench/subagent-panel';
import { InSubagentPane, TranscriptRow } from '@/workbench/transcript-rows';
import { sendCommand } from '@/workbench/use-session';
import { agentRow, timed, WorkflowAgents } from '@/workbench/workflow-agents';
// A finished shell's output is drawn with xterm, fetched when one is shown (bw-fbzd.4).
const RanTerminal = dynamic(() => import('@/workbench/ran-terminal').then((m) => m.RanTerminal), { ssr: false });




/**
 * Everything one subagent said, in the order it said it.
 *
 * By the CALL that started it, never by the agent's own id: the SDK gives a subagent
 * an id of its own and stamps everything the subagent says with the call instead,
 * and the two are different strings. Read by the agent's id, the pane opened on
 * an empty conversation every time — measured 2026-08-20, against a real chat.
 *
 * A permission question a subagent raised reaches here on the same terms as its
 * words: the SDK names the call being asked about, that call is on record as
 * the subagent's own, and the question is stamped with the call that started the
 * subagent (bw-7ks.22.5). So it is answered in the subagent's own conversation,
 * where the user can see what it was for.
 */
export function saidBy(items: TranscriptItem[], row: Pick<SubagentRow, 'id' | 'toolCallId'>): TranscriptItem[] {
  const sentBy = row.toolCallId ?? row.id;
  return items.filter((item) => 'parentId' in item && item.parentId === sentBy);
}

/**
 * The third tier of steering, and the honest one (docs/agent-workbench.md
 * §8.2.7).
 *
 * Neither provider gives anyone a private input channel into a subagent that is
 * already running, so this does not pretend to be one: what is typed goes to
 * the CHAT that sent the agent, naming which agent it is for, and the pane says
 * so both before it is sent and after. A word drawn as delivered would be a lie
 * about the road it took.
 *
 * A word that never left says so, and stays in the box. Clearing the box is how
 * this pane says the words went; clearing it on a refusal would be the same lie
 * with the evidence thrown away (bw-7ks.22.34).
 */
function RelayBox({ row, sessionId, typing }: { row: SubagentRow; sessionId: string; typing: RefObject<ComposerHandle> }) {
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);

  const send = (): void => {
    const said = text.trim();
    if (!said || sending) return;
    setSending(true);
    setRefused(null);
    void sendCommand({ type: 'agent.say', sessionId, agentId: row.id, text: said })
      .then(() => setText(''))
      .catch((e: unknown) => setRefused(`Couldn't send. ${e instanceof Error ? e.message : String(e)}`))
      .finally(() => setSending(false));
  };

  // The chat's own box, frame and button, so the two places a reader writes
  // to an agent are one control and not two that look alike (composer-editor.tsx).
  return (
    <div className="border-t border-border/60 px-4 py-3" data-testid="agent-view-relay">
      {refused && (
        <Panel asChild tone="danger" className="mb-2 text-xs text-danger">
          <p data-testid="agent-view-relay-error">{refused}</p>
        </Panel>
      )}
      <ComposerFrame>
        <ComposerEditor
          ref={typing}
          testId="agent-view-relay-text"
          value={text}
          onChange={setText}
          onKey={(e) => {
            if (e.key !== 'Enter' || e.shiftKey) return false;
            send();
            return true;
          }}
          // Only text reaches a subagent: the chat passes it on as a message.
          onFiles={() => {}}
          placeholder="Message subagent"
          className="w-full leading-6"
        />
        <div className="mt-1.5 flex items-center gap-2">
          <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">Sent via the main chat</span>
          <SendButton testId="agent-view-relay-send" disabled={sending || text.trim() === ''} onClick={send} />
        </div>
      </ComposerFrame>
    </div>
  );
}

/**
 * How long after an agent ends its transcript is read once more. A workflow's
 * agent may be reported done before its last message is in the file.
 */
const LAST_MESSAGE_MS = 1000;

interface HistoryPage {
  items: TranscriptItem[];
  cursor: number | null;
  hasOlder: boolean;
}

/** One page of an agent's transcript: the newest, or the one before `before`. */
async function historyPage(sessionId: string, sentBy: string, before?: number): Promise<HistoryPage> {
  const older = before === undefined ? '' : `&before=${before}`;
  const res = await request(`/api/workbench/history?session=${encodeURIComponent(sessionId)}&parent=${encodeURIComponent(sentBy)}${older}`);
  if (!res.ok) throw new Error(`history failed: ${res.status}`);
  const page = (await res.json()) as Partial<HistoryPage>;
  if (!Array.isArray(page.items)) throw new Error('history returned no transcript items');
  const cursor = page.cursor ?? null;
  return { items: page.items, cursor, hasOlder: page.hasOlder === true && cursor !== null };
}

/**
 * One agent's transcript: the stored pages, with the live rows on top.
 *
 * `version` is for an agent whose rows do not arrive live, such as a
 * workflow's: whenever it changes, or a live row is gone, the newest page is
 * read again.
 */
function useTranscript({
  reading,
  items,
  sentBy,
  sessionId,
  version,
  ended,
}: {
  /** False for a pane with no transcript to read. */
  reading: boolean;
  items: TranscriptItem[];
  sentBy: string;
  sessionId: string;
  version: string;
  /** Whether the agent `version` is for has ended. */
  ended: boolean;
}) {
  const live = useMemo(() => (reading ? saidBy(items, { id: sentBy, toolCallId: null }) : []), [items, reading, sentBy]);
  const [history, setHistory] = useState<TranscriptItem[]>(live);
  const [historyReady, setHistoryReady] = useState(false);
  const [cursor, setCursor] = useState<number | null>(null);
  const [hasOlder, setHasOlder] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const historyRef = useRef<HTMLDivElement>(null);
  const rowsRef = useRef<HTMLDivElement>(null);
  const prepend = useRef<{ row?: HTMLElement; top: number; height: number } | null>(null);
  const requestGeneration = useRef(0);
  const loadingOlderRef = useRef(false);
  const liveRef = useRef(live);
  const openingKeys = useRef(new Set(live.map((item) => `${item.kind}:${item.id}`)));
  liveRef.current = live;
  const said = useMemo(() => {
    const newest = new Map(live.map((item) => [`${item.kind}:${item.id}`, item]));
    const merged = history.map((item) => newest.get(`${item.kind}:${item.id}`) ?? item);
    const known = new Set(merged.map((item) => `${item.kind}:${item.id}`));
    for (const item of live) {
      const key = `${item.kind}:${item.id}`;
      if (!known.has(key) && (!historyReady || !openingKeys.current.has(key))) merged.push(item);
    }
    return withPresented(merged);
  }, [history, historyReady, live]);

  const held = useRef(history);
  held.current = history;

  useEffect(() => {
    const generation = requestGeneration.current + 1;
    requestGeneration.current = generation;
    prepend.current = null;
    openingKeys.current = new Set(liveRef.current.map((item) => `${item.kind}:${item.id}`));
    loadingOlderRef.current = false;
    setHistory(liveRef.current);
    setHistoryReady(false);
    setCursor(null);
    setHasOlder(false);
    setHistoryError(null);
    setLoadingOlder(false);
    if (!reading) return;
    void (async () => {
      try {
        const page = await historyPage(sessionId, sentBy);
        if (requestGeneration.current !== generation) return;
        setHistory(page.items);
        setHistoryReady(true);
        setCursor(page.cursor);
        setHasOlder(page.hasOlder);
      } catch (error) {
        if (requestGeneration.current === generation) {
          setHistoryError(error instanceof Error ? error.message : String(error));
        }
      }
    })();
    return () => {
      if (requestGeneration.current === generation) requestGeneration.current += 1;
    };
  }, [reading, sentBy, sessionId]);

  // A live row that is gone may have been taken back, and then it is in the
  // page that was read, too.
  const [rowsGone, setRowsGone] = useState(0);
  const before = useRef({ sentBy, live });
  useEffect(() => {
    const last = before.current;
    before.current = { sentBy, live };
    if (last.sentBy !== sentBy) return;
    const now = new Set(live.map((item) => `${item.kind}:${item.id}`));
    if (last.live.some((item) => !now.has(`${item.kind}:${item.id}`))) setRowsGone((times) => times + 1);
  }, [live, sentBy]);

  // The newest page again as the agent works, onto what is already shown.
  const revision = `${version}:${rowsGone}`;
  const readAt = useRef({ sentBy, revision });
  useEffect(() => {
    const last = readAt.current;
    readAt.current = { sentBy, revision };
    if (!reading || last.sentBy !== sentBy || last.revision === revision) return;
    let stale = false;
    const read = async (): Promise<void> => {
      const generation = requestGeneration.current;
      try {
        const page = await historyPage(sessionId, sentBy);
        if (stale || requestGeneration.current !== generation) return;
        const first = page.items[0];
        const from = first ? held.current.findIndex((item) => item.kind === first.kind && item.id === first.id) : -1;
        if (from < 0) {
          // More was said than one page holds. Start again from this page; the
          // rows before it load on scroll like any others.
          requestGeneration.current += 1;
          setLoadingOlder(false);
          setCursor(page.cursor);
          setHasOlder(page.hasOlder);
        }
        setHistory(from < 0 ? page.items : [...held.current.slice(0, from), ...page.items]);
        setHistoryReady(true);
        setHistoryError(null);
      } catch (error) {
        if (!stale && requestGeneration.current === generation) {
          setHistoryError(error instanceof Error ? error.message : String(error));
        }
      }
    };
    void read();
    const lastMessage = ended ? setTimeout(() => void read(), LAST_MESSAGE_MS) : undefined;
    return () => {
      stale = true;
      clearTimeout(lastMessage);
    };
  }, [ended, reading, revision, sentBy, sessionId]);

  // Measure the rows inserted above the existing transcript before paint.
  // A live reply below the viewport can grow in the same render.
  useLayoutEffect(() => {
    if (loadingOlder) return;
    const previous = prepend.current;
    prepend.current = null;
    const pane = historyRef.current;
    if (pane && previous) {
      pane.scrollTop += previous.row?.offsetParent === pane
        ? previous.row.offsetTop - previous.top
        : pane.scrollHeight - previous.height;
    }
    loadingOlderRef.current = false;
  }, [history, loadingOlder]);

  const loadOlder = useCallback(async (): Promise<void> => {
    if (loadingOlderRef.current || !hasOlder || cursor === null) return;
    loadingOlderRef.current = true;
    const generation = requestGeneration.current;
    setLoadingOlder(true);
    setHistoryError(null);
    try {
      const page = await historyPage(sessionId, sentBy, cursor);
      if (requestGeneration.current !== generation) return;
      const pane = historyRef.current;
      if (pane) {
        const row = Array.from(rowsRef.current?.children ?? []).find(
          (node): node is HTMLElement => node instanceof HTMLElement && node.offsetParent === pane,
        );
        prepend.current = { row, top: row?.offsetTop ?? 0, height: pane.scrollHeight };
      }
      const olderItems = page.items;
      setHistory((current) => {
        const known = new Set(current.map((item) => `${item.kind}:${item.id}`));
        return [...olderItems.filter((item) => !known.has(`${item.kind}:${item.id}`)), ...current];
      });
      setCursor(page.cursor);
      setHasOlder(page.hasOlder && page.cursor !== cursor);
    } catch (error) {
      if (requestGeneration.current === generation) {
        loadingOlderRef.current = false;
        setHistoryError(error instanceof Error ? error.message : String(error));
      }
    } finally {
      if (requestGeneration.current === generation) setLoadingOlder(false);
    }
  }, [cursor, hasOlder, sentBy, sessionId]);

  return { said, historyRef, rowsRef, historyReady, historyError, hasOlder, loadingOlder, loadOlder };
}

export interface AgentViewProps {
  row: SubagentRow;
  /** The whole conversation; what belongs to this agent is picked out here. */
  items: TranscriptItem[];
  sessionId: string;
  /** Which steering controls this chat's provider has. None is a real answer. */
  controls: AgentControl[];
  /** The chat's provider, which says why it cannot stop a subagent. */
  provider?: Provider;
  mentions: Mentions;
  onClose: () => void;
}

export function AgentView({ row: opened, items, sessionId, controls, provider, mentions, onClose }: AgentViewProps) {
  // A workflow has no conversation of its own. It opens onto its agents, and
  // each of those onto its transcript.
  const workflow = isWorkflow(opened);
  const [agentId, setAgentId] = useState<string | null>(null);
  const agent = (agentId !== null && opened.workflow?.agents.find((one) => one.id === agentId)) || null;
  const row = agent ? agentRow(agent, opened) : opened;
  const listing = workflow && !agent;
  // A command has no conversation, and never had one. What it has is a
  // terminal, and this pane draws that instead: no transcript is read for it,
  // no older pages are fetched, and no box invites the user to talk to a
  // shell (command-run.ts).
  const isShell = row.kind === 'command';
  const { said, historyRef, rowsRef, historyReady, historyError, hasOlder, loadingOlder, loadOlder } = useTranscript({
    reading: !isShell && !listing,
    items,
    sentBy: row.toolCallId ?? row.id,
    sessionId,
    version: agent ? `${row.state}:${agent.calls}:${agent.tokens}` : '',
    ended: agent !== null && isOver(row.state),
  });
  const { Icon } = KINDS[row.kind];
  const kind = agent ? 'agent' : kindNamed(row);
  const agentType = typeNamed(row);
  const state = STATES[row.state];
  const model = useModelName()(row.model);
  const effort = effortNamed(row.effort);
  // The row's own clock, not the SDK's raw count: the row that was clicked is
  // counting live between the SDK's reports, and a pane that answered `0s`
  // beside a row reading `2s` is two accounts of one agent (measured 2026-08-20).
  const now = useNow(!isOver(row.state));
  const shell = isShell ? commandRun(row, items, liveSeconds(row, now)) : null;
  const relaying = !isShell && !workflow && !isOver(row.state) && controls.includes('say');
  const sheet = useRef<HTMLDivElement>(null);
  const typing = useRef<ComposerHandle>(null);
  const agentList = useRef<HTMLDivElement>(null);
  /** Where the list was when an agent was opened from it, and whether the keyboard came back to it. */
  const leftAt = useRef<{ id: string; top: number; keyboard?: boolean } | null>(null);
  const openAgent = (id: string): void => {
    leftAt.current = { id, top: agentList.current?.scrollTop ?? 0 };
    setAgentId(id);
  };
  const goBack = (event: ReactMouseEvent): void => {
    // A key press on a button arrives as a click with no count.
    if (leftAt.current) leftAt.current.keyboard = event.detail === 0;
    setAgentId(null);
  };
  // The button that was pressed is gone with its screen. Focus goes to the pane
  // and not to a button in it, whose tooltip would open and take the first
  // Escape; the keyboard gets back the card it left from.
  useLayoutEffect(() => {
    const left = leftAt.current;
    if (!left) return;
    if (!listing) {
      sheet.current?.focus();
      return;
    }
    leftAt.current = null;
    if (agentList.current) agentList.current.scrollTop = left.top;
    const card = left.keyboard && agentList.current?.querySelector<HTMLElement>(`[data-testid="workflow-agent-open-${CSS.escape(left.id)}"]`);
    (card || sheet.current)?.focus({ preventScroll: true });
  }, [listing]);

  return (
    <Overlay
      testId="agent-view"
      label={row.what || kind}
      data-agent={row.id}
      data-said={said.length}
      onClose={onClose}
      // Into the message box when there is one, and onto the pane itself when
      // not. Left to the dialog, focus went to Background, the first button,
      // which then wore its ring and showed its tooltip on every opening.
      onOpenAutoFocus={(event) => {
        event.preventDefault();
        if (typing.current) typing.current.focus();
        else sheet.current?.focus();
      }}
    >
      {/* One shape every time it is opened, and only the conversation inside it
          moves. Sized to its content, a pane opened on a subagent that has written one
          line is a toast, and it grows as the subagent writes more.
          A shell is the exception: its terminal is a fixed number of lines, so
          it is already one shape, and stretching the pane past it left half
          the screen empty under the grid. */}
      <Panel
        ref={sheet}
        tabIndex={-1}
        tone="overlay"
        inset="none"
        className={cn(overlayPanel, 'max-w-4xl outline-none', !isShell && 'sm:h-[85vh]')}
      >
        <header className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-border/60 px-4 py-3">
          {agent && (
            <Tooltip label="Back to workflow">
              <Button size="sm" mode="icon" variant="ghost" data-testid="agent-view-back" aria-label="Back to workflow" onClick={goBack}>
                <ArrowLeft className="h-4 w-4" aria-hidden="true" />
              </Button>
            </Tooltip>
          )}
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-muted/60 text-muted-foreground">
            <Icon className="h-4 w-4" aria-hidden="true" />
          </span>
          <div className="min-w-0 flex-1">
            {/* What it is, what it was asked, then where it stands: the same
                three things the row says, in the same order, top to bottom. */}
            <div className="flex items-center gap-1.5 text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
              <span data-testid="agent-view-kind">{kind}</span>
              {agentType && (
                <>
                  <span aria-hidden="true">·</span>
                  <span className="truncate normal-case tracking-normal" data-testid="agent-view-agent-type">{agentType}</span>
                </>
              )}
            </div>
            <Tooltip label={row.what || kind}>
              <h2
                className={cn('truncate text-sm font-semibold text-foreground', isShell && 'font-mono')}
                data-testid="agent-view-what"
              >
                {row.what || kind}
              </h2>
            </Tooltip>
            {/* The same numbers the row carries, off the same clock, so opening
                one is not a different account of it from the one that was
                clicked — and none of them for a shell, which has no model,
                spent nothing, and keeps its own clock in the terminal's footer
                a few pixels below (bw-sb5g.3). */}
            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 whitespace-nowrap font-mono text-[11px] text-muted-foreground">
              <Badge variant={state.variant} appearance="light" size="xs" className="shrink-0" data-testid="agent-view-state">
                {state.label}
              </Badge>
              {!isShell && model && (
                <Tooltip label={row.model ?? undefined}>
                  <span data-testid="agent-view-model">{model}</span>
                </Tooltip>
              )}
              {!isShell && effort && (
                <Tooltip label={`Reasoning effort — ${effort}`}>
                  <span className="flex items-center gap-1" data-testid="agent-view-effort">
                    <Gauge className="h-3 w-3" aria-hidden="true" />
                    {effort}
                  </span>
                </Tooltip>
              )}
              {!isShell && (!agent || timed(row)) && (
                <span className="flex items-center gap-1" data-testid="agent-view-for">
                  <Clock className="h-3 w-3" aria-hidden="true" />
                  {forHowLong(liveSeconds(row, now))}
                </span>
              )}
              {!isShell && (
                <Tooltip label={`${row.tokens.toLocaleString()} tokens over ${row.calls} call${row.calls === 1 ? '' : 's'}`}>
                  <span className="flex items-center gap-1" data-testid="agent-view-spend">
                    <Coins className="h-3 w-3" aria-hidden="true" />
                    {spend(row.tokens)}
                  </span>
                </Tooltip>
              )}
            </div>
          </div>
          {/* On a phone the buttons take a row of their own under the title,
              which otherwise has no room left beside them. Stop acts on a
              whole workflow, so it is not drawn beside one of its agents. */}
          {!agent && (
            <div className="order-last flex w-full justify-end sm:order-none sm:w-auto">
              <AgentSteering row={row} sessionId={sessionId} controls={controls} placement="header" />
            </div>
          )}
          {!agent && steerable(row, controls) && (
            <span aria-hidden="true" className="hidden h-5 w-px shrink-0 bg-border sm:block" />
          )}
          <Button size="sm" mode="icon" variant="ghost" data-testid="agent-view-close" aria-label="Close" onClick={onClose}>
            <X className="h-4 w-4" aria-hidden="true" />
          </Button>
        </header>

        {shell ? (
          <div className="min-h-0 flex-1 overflow-y-auto p-4" data-testid="agent-view-shell">
            <RanTerminal run={shell.run} outcome={shell.outcome} rows={24} />
          </div>
        ) : listing ? (
          <div ref={agentList} className="min-h-0 flex-1 overflow-y-auto px-4 py-4" data-testid="agent-view-workflow">
            <WorkflowAgents run={row} now={now} onOpen={openAgent} />
          </div>
        ) : (
          <div
            ref={historyRef}
            className="relative flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-4 [overflow-anchor:none]"
            data-testid="agent-view-said"
            data-can-load-older={hasOlder}
            onScroll={(event) => {
              if (event.currentTarget.scrollTop <= 32) void loadOlder();
            }}
          >
            {loadingOlder && <div role="status" className="absolute inset-x-0 top-0 text-center text-[11px] text-muted-foreground" data-testid="agent-view-older-loading">Loading older messages…</div>}
            {historyError && <div role="alert" className="absolute inset-x-0 top-0 text-center text-[11px] text-red-500" data-testid="agent-view-history-error">{historyError}</div>}
            {agent && historyReady && !historyError && said.length === 0 && (
              <p className="text-center text-xs text-muted-foreground">No messages yet</p>
            )}
            <InSubagentPane.Provider value={true}>
              <ImageMenuArea>
                <div ref={rowsRef} className="contents">
                  {said.map((item) => (
                    <TranscriptRow key={item.id} item={item} sessionId={sessionId} mentions={mentions} onLook={() => {}} />
                  ))}
                </div>
              </ImageMenuArea>
            </InSubagentPane.Provider>
          </div>
        )}

        {/* Words the user typed FOR it, and where they actually went. Drawn
            as relayed, never as said to it: it never heard them. */}
        {row.relayed.length > 0 && (
          <div className="border-t border-border/60 px-4 py-3" data-testid="agent-view-relayed" data-count={row.relayed.length}>
            <h3 className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
              Your messages
            </h3>
            {row.relayed.map((said, i) => (
              <p key={i} className="mt-1 whitespace-pre-wrap text-xs text-foreground">
                {said}
              </p>
            ))}
          </div>
        )}

        {/* Not for a shell. Nothing this app could send would reach a running
            command's stdin, and a box captioned "Message subagent" under a
            terminal is an offer it cannot keep. Stopping it still can, and
            that control is in the header where it always was. */}
        {relaying && <RelayBox row={row} sessionId={sessionId} typing={typing} />}
        {provider && !isShell && !workflow && !isOver(row.state) && !controls.includes('stop') && (
          <ProviderCannot provider={provider} ability="stopSubagent" className="border-t border-border/60 px-4 py-3" />
        )}

        {/* Its answer, kept where a reader who opened this to find it looks:
            at the end of what it said, not scrolled back into the chat. Never
            for a shell: what a command "answered" is its own output, which the
            grid above already holds in full (bw-sb5g.3). */}
        {/* A workflow's agent answers in the last message above; only an error
            is missing from there. */}
        {row.result && !isShell && (!agent || row.state === 'failed') && (
          <div className="border-t border-border/60 px-4 py-3">
            <h3 className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">Result</h3>
            <p className="mt-1 whitespace-pre-wrap text-xs text-foreground" data-testid="agent-view-result">
              {row.result}
            </p>
          </div>
        )}
      </Panel>
    </Overlay>
  );
}
