/**
 * The chat's own second column: what this conversation has touched and what it
 * produced, beside the conversation instead of crammed onto the one line above
 * it. What it has spent stays on that line, where a reader watching it work can
 * see the number without opening anything (bw-7ks.22.13).
 *
 * A column has height nobody is competing for, so everything is drawn and
 * none of it is a count — docs/agent-workbench.md §8.2.1, §8.2.6.
 *
 * The way in and out is a button on the bar above, mirroring the one that
 * opens the chat list on the other edge — not a handle built into the rail
 * itself, which used to make this the one panel in the shell whose door was
 * hidden inside the room (bw-81wt.5). The choice of open-or-shut is still
 * remembered for the browser rather than for one chat: it is a way of
 * looking, the same reason the kind filter's switches are (bw-qdim).
 *
 * On a wide screen it still folds in place, part of the row: the width moves
 * and the eye follows the edge, so the transcript is not two different widths
 * on two consecutive frames. On a phone there is no room to fold anything —
 * open, it is a sheet down the whole right edge, the height of the whole screen
 * and over the bars, with a cross inside it and the rest dimmed and tappable
 * (bw-81wt.30). It floated as a small card clear of the top and bottom before
 * that, which read as a stray box rather than a panel. Shut, it takes no width
 * at all rather than leaving a sliver behind (bw-81wt.5). Anyone who asked
 * their machine for less motion gets the two ends and nothing between them
 * (bw-7ks.22.12).
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { Square } from 'lucide-react';

import { ChatConnectors } from '@/components/settings/connectors/chat-connectors';
import { Button } from '@/components/ui/button';
import { Sheet, SheetContent } from '@/components/ui/sheet';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { NOT_PHONE_SCREEN, usePhoneScreen } from '@/lib/screen-width';
import { cn } from '@/lib/utils';
import type { ConnectorAccount } from '@/workbench/connectors';
import type { SubagentRow, TranscriptItem } from '@/workbench/fold';
import { GitView } from '@/workbench/git-view';
import { LedgerPanel } from '@/workbench/ledger-view';
import type { AgentControl, RestoreRow, SessionState } from '@/workbench/protocol';
import { SubagentPanel } from '@/workbench/subagent-panel';
import { WatchersSection } from '@/workbench/watchers-section';
import { OrchestratorLink, useStopWorkers, WorkersList } from '@/workbench/workers-section';

/** Where the rail's open-or-shut is remembered between visits. */
const RIGHT_RAIL = 'workbench.right-rail';

/**
 * Open unless they shut it, and remembered.
 *
 * Written where it is CHANGED, never mirrored from an effect: an effect that
 * writes the state back runs once with the value the screen started at and
 * overwrites what was remembered before the effect that reads it has run — the
 * fault that lost the user's kind filter on every reload (bw-qdim).
 */
export function useRightRail(): [boolean, () => void] {
  const [open, setOpen] = useState(true);

  useEffect(() => {
    // Their own choice beats everything. With no choice made, a wide screen has
    // room for a column beside the conversation and a phone has not — a rail
    // that opens over the transcript on first sight is a rail they shut once and
    // then reads the app around.
    const chosen = localStorage.getItem(RIGHT_RAIL);
    setOpen(chosen === null ? window.matchMedia(NOT_PHONE_SCREEN).matches : chosen !== '0');
  }, []);

  const flip = useCallback(() => {
    setOpen((was) => {
      localStorage.setItem(RIGHT_RAIL, was ? '0' : '1');
      return !was;
    });
  }, []);

  return [open, flip];
}

/** Where the chat list's open-or-shut on a wide screen is remembered. */
const LEFT_RAIL = 'workbench.left-rail';

/**
 * Whether the chat list stands beside the conversation on a wide screen: open
 * unless they shut it, and remembered the same way as the rail above. A phone
 * does not ask — there the list is a sheet opened for one pick.
 */
export function useLeftRail(): [boolean, () => void] {
  const [open, setOpen] = useState(true);

  useEffect(() => {
    setOpen(localStorage.getItem(LEFT_RAIL) !== '0');
  }, []);

  const flip = useCallback(() => {
    setOpen((was) => {
      localStorage.setItem(LEFT_RAIL, was ? '0' : '1');
      return !was;
    });
  }, []);

  return [open, flip];
}

/** Where the rail's choice of view is remembered between visits. */
const GIT_VIEW = 'workbench.git-panel';
const GIT_DIFF = 'workbench.git-diff';

/**
 * Whether the rail is showing Git rather than what this chat has touched, and
 * remembered (bw-8dp8.5).
 *
 * Remembered for the browser and not for one chat, like the rail's own
 * open-or-shut above and like the kind filter's switches: it is a way of
 * looking, and a manager who works out of this panel wants it there in the next
 * chat too, not just the one they last pressed the button in (bw-qdim).
 *
 * Written where it is CHANGED for exactly the reason the rail above is: an
 * effect that mirrors state back into storage runs once with the value the
 * screen started at, and overwrites what was remembered before the effect that
 * reads it has run.
 *
 * Shut by default, which the rail itself is not. The rail asks the screen's
 * width, because a wide screen has room for a column beside the conversation
 * either way; this asks nothing, because a chat nobody has pressed Git in
 * should open on the chat.
 */
export function useGitPanel(): [boolean, () => void] {
  const [showing, setShowing] = useState(false);

  useEffect(() => {
    setShowing(localStorage.getItem(GIT_VIEW) === '1');
  }, []);

  const flip = useCallback(() => {
    setShowing((was) => {
      localStorage.setItem(GIT_VIEW, was ? '0' : '1');
      return !was;
    });
  }, []);

  return [showing, flip];
}

/**
 * Whether the Git panel's diff stands in for the transcript, and remembered
 * (bw-rx1y.4).
 *
 * Remembered for the browser and not for one chat, for the same reason the two
 * switches above it are: a person who reads their agents' work as a diff wants
 * it that way in the next chat too. Written where it is changed, and read in an
 * effect, for the same reason as well — an effect that mirrored state back into
 * storage would overwrite what was remembered before the read had run.
 *
 * Off by default. The diff takes the conversation's own place, and a chat that
 * opens on anything but the conversation is a chat that has answered a question
 * nobody asked.
 */
export function useGitDiff(): { diffOpen: boolean; flipDiff: () => void } {
  const [diffOpen, setDiffOpen] = useState(false);

  useEffect(() => {
    setDiffOpen(localStorage.getItem(GIT_DIFF) === '1');
  }, []);

  const flipDiff = useCallback(() => {
    setDiffOpen((was) => {
      localStorage.setItem(GIT_DIFF, was ? '0' : '1');
      return !was;
    });
  }, []);

  return { diffOpen, flipDiff };
}

function Section({ title, region = false, children }: { title: string; region?: boolean; children: React.ReactNode }) {
  const Tag = region ? 'section' : 'div';
  return (
    <Tag className="flex flex-col gap-1.5 px-3 py-2" aria-label={region ? title : undefined}>
      <h3 className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">{title}</h3>
      {children}
    </Tag>
  );
}

/**
 * The things the rail can be showing. One column, several views, because a
 * second column beside this one leaves a phone with no conversation on it.
 */
export type RailView = 'chat' | 'ledger' | 'git';

/** What the sheet is called to a screen reader on a phone. */
const RAIL_LABEL = 'Changed files';

/** What each view is called on the strip that chooses it. */
const RAIL_TAB: Record<RailView, string> = { chat: 'Agents', ledger: 'Ledger', git: 'Git' };

export interface ChatRightRailProps {
  /** The project this rail belongs to. */
  projectId: string | null;
  /*
   * Everything the Agents view is drawn from. All of it is optional, because
   * the Files tab mounts this same column with the Git tab alone and has no
   * chat behind it to have sent anything away (bw-rpgh.5).
   */
  /** Everything it handed to something else, oldest first (§8.2.7). */
  agents?: SubagentRow[];
  finishedAgentCount?: number;
  /** The conversation's own rows; a subagent's card reads its live line from them. */
  items?: readonly TranscriptItem[];
  /** Whose chat these belong to; the steering on a row acts on it. */
  sessionId?: string;
  /** What the chat is doing, and the account it runs on. Its connectors follow both. */
  state?: SessionState;
  account?: ConnectorAccount;
  /** Which steering controls this chat's provider has for them. None is a real answer. */
  agentControls?: AgentControl[];
  /** Opening one of them onto its own conversation. */
  onOpenAgent?: (id: string, row?: SubagentRow) => void;
  /** The worker chats this chat started, when it is an orchestrator. */
  workers?: RestoreRow[];
  /** The chat that started this one, when it is a worker. */
  orchestrator?: RestoreRow | null;
  /** Opening another chat of the project, a worker or its orchestrator. */
  onOpenChat?: (id: string) => void;
  open: boolean;
  /** The view shown: Changed files, unless Git was selected. */
  view?: RailView;
  /** The topic the ledger view is narrowed to, when a topic chip opened it. */
  ledgerTopic?: string | null;
  /** The project's checkout. */
  projectPath?: string | null;
  /**
   * The folder THIS chat is running in, which for a chat started in a worktree
   * is not the project's checkout. Every git call in the Git view runs against
   * it, so the rail says what the agent on this chat is actually changing
   * (bw-rx1y.1). While the chat's facts are still on their way it is null, and
   * the project's checkout stands in until they land.
   */
  workingIn?: string | null;
  /** Width of the in-row desktop column; the phone sheet stays 288px wide. */
  desktopWidth: number;
  /** Pointer is moving the desktop divider, so the column must follow it immediately. */
  resizing?: boolean;
  /**
   * Whether the chat is currently showing the diff instead of the transcript,
   * and how to flip it. The button that does it belongs in the Git panel's own
   * branch header rather than on the tab bar: it is a thing you reach for while
   * already reading what changed, and the bar above is full (bw-rx1y.4). Both
   * are optional, so a rail drawn without them draws no button at all.
   */
  diffOpen?: boolean;
  onFlipDiff?: () => void;
  /** Opening the diff on one of the Git panel's files (bw-pstm.1). */
  onShowFile?: (file: string) => void;
  /** Opening the diff on one of the Git panel's commits (bw-g6zy.5). */
  onShowCommit?: (sha: string) => void;
  /** Putting the working tree back in the diff pane. */
  onShowWorkingTree?: () => void;
  /** Which commit the diff pane is showing, so the list can mark it. */
  openCommit?: string | null;
  /**
   * Shutting it. The button that opens it is on the bar above (bw-81wt.5), and
   * on a phone that bar is behind this sheet — so the same call is what the
   * cross inside the sheet does (bw-81wt.30).
   */
  onToggle: () => void;
  /**
   * Which views this rail offers, in the order the strip draws them. Three in a
   * chat; one on the Files tab, which has no chat to have sent anything away
   * (bw-rpgh.4). A rail offering one view draws the strip anyway, so the
   * column is labelled on both tabs and reads the same on each.
   */
  views?: readonly RailView[];
  /** Choosing one of them. Without it the strip is drawn but does nothing. */
  onPickView?: (view: RailView) => void;
  /**
   * The sheet's id on a phone, for the bar button that opens it to name in its
   * `aria-controls` — which is also what keeps a press on that button from
   * counting as a press outside the sheet.
   */
  id?: string;
  /** What the dimming beside the phone sheet is called in a test. */
  scrimTestId?: string;
}

const NOTHING: never[] = [];

export function ChatRightRail({
  projectId,
  agents = NOTHING,
  finishedAgentCount,
  items = NOTHING,
  sessionId = '',
  state,
  account,
  agentControls = NOTHING,
  onOpenAgent = () => {},
  workers = NOTHING,
  orchestrator = null,
  onOpenChat,
  open,
  view = 'chat',
  ledgerTopic = null,
  projectPath = null,
  workingIn = null,
  desktopWidth,
  resizing = false,
  diffOpen = false,
  onFlipDiff,
  onShowFile,
  onShowCommit,
  onShowWorkingTree,
  openCommit,
  onToggle,
  views = ['chat', 'ledger', 'git'],
  onPickView,
  id,
  scrimTestId = 'chat-right-rail-scrim',
}: ChatRightRailProps) {
  const phone = usePhoneScreen();
  // What git has to say belongs to this chat's own folder, which is the
  // project's checkout only for a chat started there.
  const gitPath = workingIn ?? projectPath;
  const stopWorkers = useStopWorkers(workers);
  return (
    // The library's sheet, contained in the work area: on a phone a sheet down
    // the right edge with its own dimming beside it, and on a wide screen
    // (`docked`) nothing but the column of the row it has always been. Kept
    // drawn while shut, so a half-written commit message is still there when
    // it opens again, and so it can fold rather than jump.
    <Sheet
      contained
      docked={!phone}
      open={open}
      onOpenChange={(wanted) => {
        if (wanted !== open) onToggle();
      }}
    >
    <SheetContent
      forceMount
      side="right"
      hideClose
      id={id}
      aria-label={phone ? (views.includes('chat') ? RAIL_LABEL : 'Git') : undefined}
      aria-describedby={undefined}
      overlayProps={{ 'data-testid': scrimTestId, 'data-open': open }}
      data-testid="chat-right-rail"
      data-open={open}
      data-view={view}
      style={{ '--chat-right-rail-width': `${desktopWidth}px` } as React.CSSProperties}
      className={cn(
        'z-30 flex shrink-0 flex-col overflow-hidden border-border/60 bg-background',
        !resizing && 'transition-[width] duration-200 ease-out motion-reduce:transition-none',
        open
          ? // A sheet down the whole right edge on a phone, hard against the
            // side it opens from and filling everything the bars left over —
            // and on a wide screen, today's column, in the row and bordered on
            // the one side that touches it.
            //
            // `absolute` inside the work area rather than `fixed` over the
            // whole window: fixed put the sheet on top of the bar it was
            // opened from, so [chat-right-rail-toggle] was buried under it and
            // the only way from one of the rail's views to the other on a phone
            // was to shut the sheet first (bw-e3dw.9). It
            // ends flush with the bars, so there is no gap and no stray box —
            // the door simply stays in the hand that opened it.
            cn(
              'absolute inset-y-0 right-0 z-50 w-72 max-w-[85vw] border-l shadow-2xl sm:max-w-[85vw]',
              'md:static md:inset-auto md:z-30 md:h-full md:w-[var(--chat-right-rail-width)] md:max-w-none md:shadow-none',
            )
          : // Shut, it takes no width at all, on a wide screen as much as on
            // a phone. It used to keep a thin edge on a desktop because the
            // edge WAS the handle; the handle is on the bar now, so what was
            // left was two centimetres of bordered nothing down the side of
            // every wide chat (bw-81wt.17).
            'h-full w-0 border-l-0',
      )}
    >
      {/* Mounted whether or not it is open: a panel that unmounts on the way out
          has nothing left to animate, and the fold would be a jump with a delay
          in front of it. */}
      <div
        aria-hidden={!open}
        data-testid="chat-right-rail-body"
        className={cn(
          'flex min-h-0 w-72 flex-1 flex-col divide-y divide-border/60 overflow-y-auto md:w-full',
          'transition-opacity duration-150 ease-out motion-reduce:transition-none',
          open ? 'opacity-100' : 'pointer-events-none opacity-0',
        )}
      >
          {/*
            The strip that says what this column is and chooses between its two
            views. It replaces both the phone-only title that used to sit here
            and the Git button that used to sit on the tab bar: Git is a view of
            this column, not a third thing on a bar that was already full, and a
            reader who has the column open should be able to change what is in
            it without leaving it (bw-rpgh.4).

            Drawn at every width, unlike the title it replaces — the desktop
            needs it too now that the bar no longer carries the Git button.
          */}
          <div className="shrink-0 px-2 py-1.5">
            <Tabs value={view} onValueChange={(next) => onPickView?.(next as RailView)}>
              <TabsList data-testid="rail-tabs" className="w-full">
                {views.map((name) => (
                  <TabsTrigger
                    key={name}
                    value={name}
                    data-testid={`rail-tab-${name}`}
                    className="flex-1"
                  >
                    {RAIL_TAB[name]}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          </div>
          {/* Keyed on the folder: the view holds a repository's status, its log
              and a half-written commit message, and none of that survives a
              move to another tree. Facts arriving late flip this from the
              project to the worktree, and the project's answers must go with
              the old mount rather than sit on screen under the new path. */}
          {view === 'git' && (
            <GitView
              key={gitPath ?? ''}
              path={gitPath}
              sessionId={sessionId}
              shown={open}
              diffOpen={diffOpen}
              onFlipDiff={onFlipDiff}
              onShowFile={onShowFile}
              onShowCommit={onShowCommit}
              onShowWorkingTree={onShowWorkingTree}
              openCommit={openCommit}
            />
          )}

          {view === 'ledger' && sessionId && (
            <LedgerPanel sessionId={sessionId} topic={ledgerTopic} onOpenChat={(id) => onOpenChat?.(id)} />
          )}

          {view === 'chat' && (
            <>
          {orchestrator && onOpenChat && (
            <Section title="Orchestrator" region>
              <OrchestratorLink orchestrator={orchestrator} onOpen={onOpenChat} />
            </Section>
          )}
          {workers.length > 0 && onOpenChat && (
            <Section title="Workers" region>
              <WorkersList workers={workers} onOpen={onOpenChat} />
              <Button
                variant="outline"
                size="xs"
                className="self-start"
                disabled={!stopWorkers.canStop}
                onClick={() => void stopWorkers.stop()}
              >
                <Square className="h-3.5 w-3.5" aria-hidden="true" />
                Stop workers
              </Button>
              {stopWorkers.failed && <p className="text-xs text-danger">{stopWorkers.failed}</p>}
            </Section>
          )}
          {(agents.length > 0 || (finishedAgentCount ?? 0) > 0) && (
            <Section title="Subagents">
              <SubagentPanel
                agents={agents}
                finishedAgentCount={finishedAgentCount}
                items={items}
                sessionId={sessionId}
                controls={agentControls}
                onOpen={onOpenAgent}
              />
            </Section>
          )}
          {sessionId && (
            <Section title="Watchers" region>
              <WatchersSection sessionId={sessionId} />
            </Section>
          )}
          {sessionId && (
            <Section title="Connectors" region>
              <ChatConnectors sessionId={sessionId} projectId={projectId} shown={open} state={state} account={account} />
            </Section>
          )}

            </>
          )}
      </div>
    </SheetContent>
    </Sheet>
  );
}
