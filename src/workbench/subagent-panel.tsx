/**
 * Every subagent and background task the chat started, as rows beside the conversation
 * (docs/agent-workbench.md §8.2.7).
 *
 * It lists more than subagents: the SDK's own list of background work
 * names four kinds — a subagent given a brief, a command left running, a watch, a
 * scripted run of agents — and all four are work this chat is waiting on, so
 * all four get a row and the kind is a mark on the row rather than a list of
 * its own.
 *
 * The numbers were always arriving and were always thrown away: elapsed, spend
 * and call count come from the SDK's own progress messages, and the model from
 * the subagent's own messages. Nothing here asks for anything new.
 *
 * A row counts its own seconds between the SDK's reports, because those arrive
 * about twice a minute and a clock that moves in half-minute jumps reads as a
 * clock that has stopped. The SDK's own count wins the moment it arrives: it
 * knows about pauses, and this does not.
 *
 * A finished row goes quiet — dimmed, its live line dropped — and keeps its
 * result, because a row that throws the answer away is a row the user has to
 * go and find the answer for.
 *
 * The finished ones also go BELOW: what is still running is drawn first and on
 * its own, and the rest sit behind one control that names how many there are.
 * A session that starts forty subagents used to draw forty rows, and the two
 * still working were somewhere in the middle of them (bw-pl2v.2).
 */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

import { Bot, Clock, Coins, Cpu, Eye, Gauge, SendToBack, Square, Terminal, Workflow } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';
import { animateAction, useMotionChange } from '@/lib/interaction-motion';
import { AgentCard, CardAction, CardActions, CardStat, GroupedCardList, groupLabel } from '@/workbench/agent-card';
import { subagentState } from '@/workbench/chat-state';
import { forHowLong } from '@/workbench/elapsed';
import type { SubagentRow, TranscriptItem } from '@/workbench/fold';
import { effortInWords } from '@/workbench/in-words';
import type { AgentControl, AgentKind, AgentState, WorkflowAgent } from '@/workbench/protocol';
import { isOver } from '@/workbench/protocol';
import { useModelName } from '@/workbench/providers';
import { sendCommand } from '@/workbench/use-session';

export { isOver };

/** How often a running row re-reads the clock. */
const TICK_MS = 1000;

/**
 * What each kind is called on its row, and what it is drawn with.
 *
 * Exported so the sidecar's own words can be checked against it: a kind the
 * driver invents and this does not know draws an empty row.
 */
export const KINDS: Record<AgentKind, { label: string; Icon: typeof Bot }> = {
  subagent: { label: 'subagent', Icon: Bot },
  // A shell, because that is what the user is looking at. `command` was the
  // word for the EVENT that started it, and on the row it read as one more
  // subagent with a different glyph (bw-sb5g.2).
  command: { label: 'shell', Icon: Terminal },
  watch: { label: 'watch', Icon: Eye },
  run: { label: 'run', Icon: Workflow },
};

/** What each state is called, and how loudly it is drawn. Exported for the same reason as the kinds above. */
export const STATES: Record<AgentState, { label: string; variant: 'secondary' | 'warning' | 'destructive' | 'success' }> = {
  running: { label: 'running', variant: 'secondary' },
  waiting: { label: 'needs input', variant: 'warning' },
  parked: { label: 'background', variant: 'secondary' },
  done: { label: 'done', variant: 'success' },
  failed: { label: 'failed', variant: 'destructive' },
  stopped: { label: 'stopped', variant: 'secondary' },
};

/** Whether this row is a workflow: phases of agents run by one script. */
export function isWorkflow(row: Pick<SubagentRow, 'kind' | 'agentType' | 'workflow'>): boolean {
  return row.kind === 'run' && (row.workflow !== undefined || row.agentType === 'workflow');
}

/** What a row is called: its kind, or `workflow` for the run that is one. */
export function kindNamed(row: SubagentRow): string {
  return isWorkflow(row) ? 'workflow' : KINDS[row.kind].label;
}

/** The agent definition a row runs, or null when its kind already says it. */
export function typeNamed(row: SubagentRow): string | null {
  return isWorkflow(row) || row.agentType === kindNamed(row) ? null : row.agentType;
}

/**
 * Seconds, rounded to the unit a glance needs.
 *
 * The reading itself is the app's one clock (elapsed.ts) — it started here, and
 * moved out when the chat's own counts turned out to be saying `109s` for the
 * same length of time this column has always called `1m 49s` (bw-jaoz.6). Still
 * exported from here, because this is the name every caller knows it by.
 */
export { forHowLong };

/**
 * Tokens, short enough to sit beside a clock.
 *
 * Rounded rather than exact, because the exact figure is on the row's own title
 * and nobody reads seven digits at a glance.
 */
export function spend(tokens: number): string {
  if (tokens < 1000) return `${Math.max(0, Math.round(tokens))}`;
  if (tokens < 1_000_000) return `${(tokens / 1000).toFixed(tokens < 10_000 ? 1 : 0)}k`;
  return `${(tokens / 1_000_000).toFixed(1)}M`;
}

/** How many of a workflow's agents are done, such as `3/8 agents`. */
export function agentsDone(agents: readonly WorkflowAgent[]): string {
  const done = agents.filter((agent) => agent.state === 'done').length;
  return `${done}/${agents.length} agent${agents.length === 1 ? '' : 's'}`;
}

/** The reasoning effort a subagent runs at, in the words the effort picker uses. */
export function effortNamed(effort: string | null | undefined): string | null {
  return effort ? effortInWords(effort) : null;
}

/**
 * How long this row has been going, live between the SDK's own reports.
 *
 * Exported because the row and the conversation opened from it must say the
 * same number: two accounts of one agent, differing by whatever has happened
 * since the SDK last reported, is worse than one.
 */
export function liveSeconds(row: SubagentRow, now: number): number {
  if (isOver(row.state)) return row.seconds;
  const mine = row.startedAt ? (now - row.startedAt) / 1000 : 0;
  // The SDK's count knows about pauses and this one does not, so it wins
  // whenever it is the larger of the two.
  return Math.max(row.seconds, mine);
}

/**
 * One clock for the whole screen, ticking only while something is still going.
 *
 * One, because two of them drift: a row and the pane opened from it each ran
 * their own second and rounded to different numbers, so the row read `2s` while
 * the conversation opened from it read `1s` (measured 2026-08-20). There is one
 * interval and one instant, and a reader joining late joins on the instant
 * everybody else is already on.
 *
 * Only while something runs, because a panel of finished rows that re-renders
 * every second is a panel that costs a frame a second to say nothing.
 */
let sharedNow = 0;
const readers = new Set<(now: number) => void>();
let beat: ReturnType<typeof setInterval> | null = null;

function joinTheClock(read: (now: number) => void): () => void {
  if (!beat) {
    sharedNow = Date.now();
    beat = setInterval(() => {
      sharedNow = Date.now();
      readers.forEach((r) => r(sharedNow));
    }, TICK_MS);
  }
  readers.add(read);
  read(sharedNow);
  return () => {
    readers.delete(read);
    if (readers.size === 0 && beat) {
      clearInterval(beat);
      beat = null;
    }
  };
}

export function useNow(live: boolean): number {
  const [now, setNow] = useState(() => (beat ? sharedNow : Date.now()));
  useEffect(() => (live ? joinTheClock(setNow) : undefined), [live]);
  return now;
}

/** Whether {@link AgentSteering} draws anything for this agent: it is still going, and one of its controls applies. */
export function steerable(row: SubagentRow, controls: AgentControl[]): boolean {
  if (isOver(row.state)) return false;
  return controls.includes('stop') || canPark(row, controls);
}

/** A workflow already runs in the background, so there is nowhere to send it. */
function canPark(row: SubagentRow, controls: AgentControl[]): boolean {
  return controls.includes('park') && row.state !== 'parked' && !isWorkflow(row);
}

/**
 * The two exact controls on one running row (docs/agent-workbench.md §8.2.7):
 * stop it, or send it to the background and let it run on. Both are the
 * provider's own.
 *
 * Only what the provider actually has. A control the driver did not name is not
 * drawn — a button that cannot do the thing written on it is worse than no
 * button (decision 13) — and a chat nobody is driving names none of them, which
 * is the truth: there is nothing there to steer with.
 *
 * Nothing is drawn once the work is over, and the background control goes once
 * it is already in the background: there is no backgrounding a thing that is already in
 * the background.
 *
 * A click that does not land says so. The button coming back to life is what
 * success looks like, so a refused stop that only re-enabled the button would
 * be indistinguishable from a stop that worked — and the user would walk away
 * believing an agent had been stopped that is still running (bw-7ks.22.34).
 */
export function AgentSteering({
  row,
  sessionId,
  controls,
  placement = 'row',
}: {
  row: SubagentRow;
  sessionId: string;
  controls: AgentControl[];
  /**
   * `row` is the strip under a card in the list, ruled off from it. `header`
   * is the same two buttons in the pane's top bar, beside its close button,
   * where a rule above them is a line through the middle of the bar.
   */
  placement?: 'row' | 'header';
}) {
  const [busy, setBusy] = useState<AgentControl | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const canStop = controls.includes('stop');
  const canBackground = canPark(row, controls);
  const stopLabel = isWorkflow(row) ? 'Stop workflow' : 'Stop subagent';
  if (!steerable(row, controls)) return null;

  const act = (what: 'stop' | 'park'): void => {
    setBusy(what);
    setRefused(null);
    // Reset as soon as the request returns, not when the row changes: the
    // outcome comes from the SDK on the row's own state, and a button waiting
    // for that would stay busy forever after a refusal.
    void sendCommand({ type: what === 'stop' ? 'agent.stop' : 'agent.park', sessionId, agentId: row.id })
      .catch((e: unknown) =>
        setRefused(
          `${what === 'stop' ? "Couldn't stop" : "Couldn't send to the background"}. ${e instanceof Error ? e.message : String(e)}`,
        ),
      )
      .finally(() => setBusy(null));
  };

  if (placement === 'row') {
    return (
      <CardActions testId="subagent-steer" error={refused} errorTestId="subagent-steer-error">
        {canBackground && (
          <CardAction label="Run in background" icon={SendToBack} testId="subagent-park" disabled={busy !== null} onClick={() => act('park')} />
        )}
        {canStop && (
          <CardAction label={stopLabel} icon={Square} testId="subagent-stop" disabled={busy !== null} onClick={() => act('stop')} />
        )}
      </CardActions>
    );
  }
  return (
    <div className="flex flex-col items-end">
      <div data-testid="subagent-steer" className="flex items-center gap-1">
        {canBackground && (
          <Tooltip label="Run in background">
            <Button size="sm" variant="outline" data-testid="subagent-park" disabled={busy !== null} onClick={() => act('park')}>
              <SendToBack className="h-3.5 w-3.5" aria-hidden="true" />
              Background
            </Button>
          </Tooltip>
        )}
        {canStop && (
          <Tooltip label={stopLabel}>
            <Button size="sm" variant="outline" data-testid="subagent-stop" disabled={busy !== null} onClick={() => act('stop')}>
              <Square className="h-3.5 w-3.5" aria-hidden="true" />
              Stop
            </Button>
          </Tooltip>
        )}
      </div>
      {refused && (
        <p data-testid="subagent-steer-error" className="mt-1 max-w-64 text-right text-[11px] text-red-500">
          {refused}
        </p>
      )}
    </div>
  );
}

function AgentRow({
  row,
  items,
  now,
  sessionId,
  controls,
  onOpen,
}: {
  row: SubagentRow;
  items: readonly TranscriptItem[];
  now: number;
  sessionId: string;
  controls: AgentControl[];
  onOpen?: (id: string, row?: SubagentRow) => void;
}) {
  const { Icon } = KINDS[row.kind];
  const kind = kindNamed(row);
  const agentType = typeNamed(row);
  const agents = row.workflow?.agents ?? [];
  const model = useModelName()(row.model);
  const effort = effortNamed(row.effort);
  const over = isOver(row.state);
  // A shell is not a subagent, and the row says less about it because there is
  // less to say: no agent spent tokens on it, and its answer is the output it
  // printed rather than a paragraph worth quoting here (bw-sb5g.2).
  const shell = row.kind === 'command';

  return (
    // The row's own facts stay on a box of their own, which tests and the
    // e2e suites find it by; the card inside is the one every agent shares.
    <div data-testid="subagent-row" data-agent={row.id} data-kind={row.kind} data-state={row.state} className="min-w-0">
      <AgentCard
        kind={row.kind}
        kindLabel={kind}
        kindTestId="subagent-kind"
        icon={<Icon className="h-3.5 w-3.5" aria-hidden="true" />}
        // Which agent definition the SDK was asked for, when it said one. Cut
        // short only where the card ends, its full name on the tooltip.
        badge={
          agentType && (
            <Tooltip label={agentType}>
              <span data-testid="subagent-agent-type" className="min-w-0 truncate text-[10px] font-medium text-foreground/80">
                {agentType}
              </span>
            </Tooltip>
          )
        }
        name={row.what || kind}
        nameTip={row.what}
        nameTestId="subagent-what"
        openLabel={row.what ? `Open ${row.what}` : `Open this ${kind}`}
        openTestId="subagent-open"
        onOpen={onOpen ? () => onOpen(row.id, row) : undefined}
        // Over is quiet: the eye belongs on whatever is still moving.
        quiet={over}
        stats={
          <>
            {model && (
              <CardStat icon={Cpu} slot="agent-card-model" testId="subagent-model" tip={row.model ?? undefined} shrink>
                {model}
              </CardStat>
            )}
            {effort && (
              <CardStat icon={Gauge} testId="subagent-effort" tip={`Reasoning effort — ${effort}`} shrink>
                {effort}
              </CardStat>
            )}
            <CardStat icon={Clock} slot="agent-card-for" testId="subagent-for">
              {forHowLong(liveSeconds(row, now))}
            </CardStat>
            {/* Nothing was billed for a shell: a command is run by this machine, not a model (bw-sb5g.2). */}
            {!shell && (
              <CardStat
                icon={Coins}
                testId="subagent-spend"
                tip={`${row.tokens.toLocaleString()} tokens over ${row.calls} call${row.calls === 1 ? '' : 's'}`}
              >
                {spend(row.tokens)}
              </CardStat>
            )}
            {agents.length > 0 && <CardStat testId="subagent-agents">{agentsDone(agents)}</CardStat>}
            {row.calls > 0 && (
              <CardStat testId="subagent-calls">
                {row.calls} call{row.calls === 1 ? '' : 's'}
              </CardStat>
            )}
          </>
        }
        state={subagentState(row, items)}
        stateTestId="subagent-state"
        // Its answer once it is done. A shell has no answer to quote; its output
        // is in the panel it opens (bw-sb5g.2).
        after={
          over &&
          row.result &&
          !shell && (
            <Tooltip label={row.result}>
              <p data-testid="subagent-result" className="line-clamp-2 text-[11px] text-muted-foreground">
                {row.result}
              </p>
            </Tooltip>
          )
        }
        actions={<AgentSteering row={row} sessionId={sessionId} controls={controls} />}
      />
    </div>
  );
}

export interface SubagentPanelProps {
  agents: SubagentRow[];
  finishedAgentCount?: number;
  /**
   * The conversation's own rows, which is where a subagent's live line is read
   * from: its rows carry the call that started it, and they arrive as they happen
   * rather than twice a minute (see {@link subagentState}).
   */
  items: readonly TranscriptItem[];
  /** Whose chat these belong to; the steering acts on it. */
  sessionId: string;
  /** Which steering controls this chat's provider has. None is a real answer. */
  controls: AgentControl[];
  /** Opening one: its own conversation, which is the row's whole point. */
  onOpen?: (id: string, row?: SubagentRow) => void;
}

/**
 * What the control under the running rows says.
 *
 * It carries its own count, because the user's question before opening it is
 * how many there are, and a bare chevron answers that with nothing. It says
 * *finished* rather than naming one of the three states behind it: `done`,
 * `failed` and `stopped` all live in there, and every row still wears its own
 * word once it is open.
 */
export function finishedLabel(showing: boolean, count: number): string {
  return groupLabel(showing, count, 'completed');
}

export function SubagentPanel(props: SubagentPanelProps) {
  // A new chat starts collapsed and cannot receive an older chat's pending page.
  return <SubagentPanelContents key={props.sessionId} {...props} />;
}

function SubagentPanelContents({ agents, finishedAgentCount, items, sessionId, controls, onOpen }: SubagentPanelProps) {
  const now = useNow(agents.some((a) => !isOver(a.state)));
  const [showingFinished, setShowingFinished] = useState(false);
  const [pages, setPages] = useState<SubagentRow[]>([]);
  const [cursor, setCursor] = useState<number | null>(null);
  const [hasMore, setHasMore] = useState(true);
  const [loaded, setLoaded] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);
  const generation = useRef(0);
  useEffect(() => () => { generation.current += 1; }, []);
  useEffect(() => {
    // Reconnect snapshots can move live completions into historical storage.
    // Discard pages from the previous snapshot, even if neither count is zero.
    generation.current += 1;
    inFlight.current = false;
    setPages([]);
    setCursor(null);
    setHasMore(true);
    setLoaded(false);
    setLoading(false);
    setError(null);
  }, [finishedAgentCount]);

  const load = useCallback(async () => {
    if (inFlight.current) return;
    const current = generation.current;
    inFlight.current = true;
    setLoading(true);
    setError(null);
    try {
      const after = cursor === null ? '' : `&after=${cursor}`;
      const res = await request(`/api/workbench/agents?session=${encodeURIComponent(sessionId)}${after}`);
      if (!res.ok) throw new Error('Couldn’t load completed agents. Try again.');
      const page = await res.json() as { agents: SubagentRow[]; cursor: number | null; hasMore: boolean };
      if (generation.current !== current) return;
      setPages(was => [...new Map([...was, ...page.agents].map(row => [row.id, row])).values()]);
      setCursor(page.cursor);
      setHasMore(page.hasMore && page.cursor !== null && page.cursor !== cursor);
      setLoaded(true);
    } catch {
      if (generation.current === current) setError('Couldn’t load completed agents. Try again.');
    } finally {
      if (generation.current === current) { inFlight.current = false; setLoading(false); }
    }
  }, [cursor, sessionId]);
  useEffect(() => {
    if (showingFinished && !loaded && !loading && !error && (finishedAgentCount ?? 0) > 0) void load();
  }, [showingFinished, loaded, loading, error, finishedAgentCount, load]);
  const running = agents.filter(a => !isOver(a.state));
  const marker = useRef<SVGSVGElement>(null);
  useMotionChange(sessionId, agents, previous => {
    // History may load a page of completed agents. Only a live agent that
    // just finished belongs in the transition to the completed group.
    const active = new Set(previous.filter(a => !isOver(a.state)).map(a => a.id));
    if (!agents.some(a => a.state === 'done' && active.has(a.id))) return;
    animateAction(marker.current, 'subagent-complete', [
      { translate: '-54px -32px', opacity: 0, scale: '1.25' },
      { translate: '-22px -26px', opacity: 1, offset: .34 },
      { translate: '0 0', opacity: 1, scale: '1', offset: .78 },
      { translate: '0 0', opacity: 0, scale: '.75' },
    ], 510);
  });
  const liveFinished = agents.filter(a => isOver(a.state));
  const finishedCount = (finishedAgentCount ?? 0) + liveFinished.length;
  // A live completion wins over a historical page, including when they race.
  const finished = [...new Map([...pages, ...agents].map(row => [row.id, row])).values()].filter(a => isOver(a.state));
  const expand = () => {
    setShowingFinished(was => !was);
  };
  if (running.length === 0 && finishedCount === 0) return null;

  const draw = (row: SubagentRow) => (
    <AgentRow
      key={row.id}
      row={row}
      items={items}
      now={now}
      sessionId={sessionId}
      controls={controls}
      onOpen={onOpen}
    />
  );

  return (
    <div
      data-testid="subagent-panel"
      data-rows={running.length + finishedCount}
      data-running={running.length}
      data-finished={finishedCount}
    >
      <GroupedCardList
        live={running}
        finishedMarker={<Bot ref={marker} aria-hidden className="pointer-events-none size-4 shrink-0 text-success opacity-0" />}
        finished={finished}
        finishedCount={finishedCount}
        keyOf={(row) => row.id}
        draw={draw}
        showing={showingFinished}
        onToggle={expand}
        liveTestId="subagent-running"
        finishedTestId="subagent-stopped"
        finishedFooter={
          <>
            {loading && <p role="status">Loading…</p>}
            {error && <p role="alert">{error}</p>}
            {!loading && (error || (loaded && hasMore)) && (
              <Button size="sm" variant="ghost" data-testid="load-more-agents" onClick={() => void load()}>
                {error ? 'Retry' : 'Load more'}
              </Button>
            )}
          </>
        }
      />
    </div>
  );
}
