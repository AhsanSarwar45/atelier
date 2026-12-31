/**
 * The Chat tab: transcript, composer, Stop button, permission cards, the tool
 * feed with its diffs and subagent nesting, and the checklist.
 *
 * Design: docs/agent-workbench.md §8.2. The sidebar, the card rail and the
 * report viewer arrive with their own work items.
 */
'use client';

import { Fragment, memo, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type CSSProperties, type Dispatch, type KeyboardEvent, type ReactNode, type RefObject, type SetStateAction } from 'react';

import Link from 'next/link';
import { useSearchParams } from 'next/navigation';

import { AlertTriangle, AppWindow, ArrowDown, Ban, ArrowUp, Check, CheckCheck, Circle, ChevronDown, ChevronRight, Clock3, FileDiff, Folder, FolderGit2, Gauge, GitBranch, GitCommitHorizontal, ListChecks, ListFilter, MessageSquare, MoreHorizontal, PanelLeft, PanelLeftClose, PanelRight, PanelRightClose, Plus, SlidersHorizontal, Square, Star, UserRound, Users, Workflow, X } from 'lucide-react';

import { type Mentions } from '@/components/markdown-body';
import { ReferenceBadge } from '@/components/reference-badge';
import { WorkflowsToolButton, useWorkflowMenu } from '@/components/settings/workflow-runs';
import { TabLead, TabTools, TabTrail, ToolButton } from '@/components/shell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Checkbox } from '@/components/ui/checkbox';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Panel } from '@/components/ui/panel';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { ReadFailed } from '@/components/ui/read-failed';
import { Row } from '@/components/ui/row';
import { Separator } from '@/components/ui/separator';
import { Sheet, SheetContent } from '@/components/ui/sheet';
import { Spinner } from '@/components/ui/spinner';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { Tooltip } from '@/components/ui/tooltip';
import { useRouter } from '@/hooks/use-router';
import { useShutOnNavigation } from '@/hooks/use-shut-on-navigation';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { useStickToBottom } from '@/hooks/use-stick-to-bottom';
import { useTasksOn } from '@/hooks/use-tasks-on';
import { toast } from '@/hooks/use-toast';
import { isTouchScreen } from '@/hooks/use-touch-screen';
import { addressWith, whereFrom } from '@/lib/address';
import * as api from '@/lib/api';
import type { MentionPlace } from '@/lib/api';
import { hueFor } from '@/lib/hue';
import { animateAction, motionAllowed, motionDuration, prepareExit } from '@/lib/interaction-motion';
import { isPhoneScreen, usePhoneScreen } from '@/lib/screen-width';
import { confirmMove, pushAddress } from '@/lib/unsaved';
import { cn } from '@/lib/utils';
import { useWindowEdge } from '@/lib/window-edges';
import { accountLabel } from '@/workbench/account-name';
import { SignedOutMark, useStanding } from '@/workbench/account-standing';
import { ChoiceSubmenu, PickedMark, accountOptions, glued, modelAndEffortOptions, useOffered } from '@/workbench/agent-choice';
import { AgentView } from '@/workbench/agent-view';
import { tellPhotoPlace } from '@/workbench/android-app';
import { AttachButton } from '@/workbench/attach-button';
import { opens } from '@/workbench/attachment-look';
import { AttachmentTile } from '@/workbench/attachment-tile';
import { AttachmentViewer } from '@/workbench/attachment-viewer';
import type { ChatHost, ChatMessage } from '@/workbench/chat-host';
import { ChatMotion, useArrival, useChatMotion } from '@/workbench/chat-motion';
import motionStyles from '@/workbench/chat-motion.module.css';
import { ChatPlaceContext } from '@/workbench/chat-place';
import { ChatRightRail, useGitDiff, useGitPanel, useLeftRail, useRightRail, type RailView } from '@/workbench/chat-right-rail';
import { ChatSection } from '@/workbench/chat-section';
import { ChatSidebar } from '@/workbench/chat-sidebar';
import { chatState, counting, externalSessionLine, withoutActivity } from '@/workbench/chat-state';
import { ControlSnapshot } from '@/workbench/chat-widget-view';
import { imageIds, imageMarker, imageId, promptFromDraft, promptParts, whyNot } from '@/workbench/composer-attachments';
import type { DraftImage } from '@/workbench/composer-attachments';
import { ComposerEditor, ComposerFrame, SendButton, type ComposerHandle } from '@/workbench/composer-editor';
import { commandFeed, mentionCompletions } from '@/workbench/composer-files';
import { DEVICE_PREFERENCES } from '@/workbench/device-preferences';
import { draftFiles, withoutFile, type DraftFile } from '@/workbench/draft-files';
import { DraftViewer } from '@/workbench/draft-viewer';
import {
  readUnsentLine,
  useTypedSomething,
  useUnsentLineText,
  useUnsentImages,
  writeUnsentImages,
  writeUnsentLine,
} from '@/workbench/drafts';
import { DrawnTranscript, useUsedControls } from '@/workbench/drawn-transcript';
import { FileDropTarget } from '@/workbench/file-drop';
import { KindFilter, NothingShowing } from '@/workbench/filter-tree';
import type { SubagentRow } from '@/workbench/fold';
import { forgetFreshChatSettings, useFreshChatSettings } from '@/workbench/fresh-chat-settings';
import { GitDiffView, type DiffFocus } from '@/workbench/git-diff-view';
import { useGitMentions } from '@/workbench/git-mention';
import { AddImageContext, ImageMenuArea } from '@/workbench/image-menu';
import { inWords } from '@/workbench/in-words';
import { useExternalSessionsStale, useExternalSessionMap, useLiveSessionWhere, usePlanUsage, useRunningElsewhere, useRunningSaidAt, useStoppedLevel } from '@/workbench/live';
import { MemoryBadge } from '@/workbench/memory-badge';
import { openableAsks, openableIn, timesIn } from '@/workbench/mentions';
import { EVERYTHING, hisDoing, remember, remembered, fromSubagent, showing as stillShowing, type KindId } from '@/workbench/message-filter';
import { MessageRepliesContext, messageAsDraft, quoted, type Message, type MessageReplies } from '@/workbench/message-menu';
import { ModelIcon } from '@/workbench/model-icon';
import { CHIP_GAP, ModeMark } from '@/workbench/model-mode-chips';
import { modelRow, starredRow, type DefaultModel, type ProviderDefaultsReply } from '@/workbench/model-rows';
import { loadNewChatDefaults, NO_DEFAULTS, saveNewChatAutoApprove, saveNewChatProfile, saveNewChatProvider, type NewChatDefaults } from '@/workbench/new-chat-defaults';
import { PathChip } from '@/workbench/path-chip';
import { usePathActions } from '@/workbench/path-menu';
import { pathsIn, type Rooted } from '@/workbench/paths';
import { usePathsOnDisk, type Disk } from '@/workbench/paths-on-disk';
import { linesInFlight, worthDrawing, type PendingSend } from '@/workbench/pending-sends';
import { withPresented } from '@/workbench/presented';
import type { Provider, QueuedMessage, ImagePayload, LookableImage, OnLook, ProfileChoice, SessionConfigOption, WbpCommand, WorkersChoice } from '@/workbench/protocol';
import { PROVIDER_DEFAULT_MODEL, SYSTEM_PROFILE, newId, startingChat } from '@/workbench/protocol';
import { ProviderIcon, ProfileBadge } from '@/workbench/provider-icon';
import { currentProviderMessages } from '@/workbench/provider-messages';
import { modeWords } from '@/workbench/provider-modes';
import {
  firstAvailableProvider,
  providerCan,
  providerInfo,
  providerIsAvailable,
  providerName,
  ChatModels,
  useModelName,
  useModelWords,
  useProviderList,
  useProviders,
  whyUnavailable,
  type ProviderInfo,
} from '@/workbench/providers';
import { QueuedMessages } from '@/workbench/queued-messages';
import { useDescribeReference, type DescribeReference } from '@/workbench/reference-names';
import { findReferences, parseDiffId, resolveReference, type AtelierKind, type Reference as FileReference } from '@/workbench/references';
import { RefreshStatus } from '@/workbench/refresh-status';
import { ResizeDivider, rememberedPanelWidth } from '@/workbench/resize-divider';
import { conversationOf, openElsewhere, sessionOwnership, streamStillAnswers } from '@/workbench/running';
import { SearchPanel } from '@/workbench/search-panel';
import { SectionHeading } from '@/workbench/section-heading';
import { ChatAccount, useSignIn } from '@/workbench/sign-in-dialog';
import { SplitPaths } from '@/workbench/split-paths';
import { ChipRow } from '@/workbench/status-chips';
import { drawnRows } from '@/workbench/system-messages';
import { checklistForTasks, finished, type ChecklistItem } from '@/workbench/tasks/checklist';
import { tallyLine } from '@/workbench/tasks/checks';
import { ComposerPrefillContext, prefillChat } from '@/workbench/tasks/composer-prefill';
import { startTaskIn, takeComposerFocus, takeNewChatLine } from '@/workbench/tasks/new-task';
import { byNumber, LiveTasksContext, useTasks } from '@/workbench/tasks/use-tasks';
import { ASKS_FOR_TASK, TaskWorkInChip, composerWorkInKey, forgetWorkIn, workInNow } from '@/workbench/tasks/work-in';
import { ContextChip, TokenView } from '@/workbench/token-view';
import { whatItRan, whileItRuns } from '@/workbench/tool-call-summary';
import { WorkingLine, whatItWasAsked } from '@/workbench/transcript-rows';
import { UsageStoppedBanner } from '@/workbench/usage-stopped-banner';
import { PlanChip, UsageView } from '@/workbench/usage-view';
import { useModelsRevision } from '@/workbench/use-models-revision';
import { isBusy, isMidTurn, readAndKeep, sendCommand, useSession, useSessionFactsRead, useSessionView, useThinkingTokens, type TranscriptItem } from '@/workbench/use-session';
import { useSizeTransition } from '@/workbench/use-size-transition';
import { useWaitingState, waitingInChat } from '@/workbench/waiting';
import { WaitingBar } from '@/workbench/waiting-bar';
import { useWorkerLinks } from '@/workbench/workers-section';
import { WorkflowStageChip, useWorkflowStage } from '@/workbench/workflow-stage-chip';
import { workingLine } from '@/workbench/working-line';
import { WorkspacePicker, folderName, type Where } from '@/workbench/workspace-picker';
import { WorktreeBadge } from '@/workbench/worktree-badge';
import { FOLDER_FIXED, WorktreeMissing } from '@/workbench/worktree-missing';

import { ActiveGuidance } from './active-guidance';

/** Why a chat on `from` cannot move to `provider`, or null when it can. */
function cannotMoveTo(to: ProviderInfo, from: Provider): string | null {
  if (to.provider === from) return `This chat already uses ${to.name}.`;
  if (to.can.accounts !== true) return `A chat can't be switched to ${to.name}.`;
  return null;
}

/** The chat being forked, and the message it is forked at, or its end. */
interface ForkSource {
  sessionId: string;
  provider: Provider;
  at: Message | null;
}

export { ImageViewer } from '@/workbench/image-viewer';

// The handle between the rails and the transcript lives beside the Files tab's
// copy of the same handle. Re-exported because this is where every caller has
// always reached for it.
export { ResizeDivider } from '@/workbench/resize-divider';

/** Where the "show me everything" switch is remembered between visits. */
const EVERY_CHAT = 'workbench.every-chat';

/** The starting mark while nothing has been sent — one value, so it never re-renders. */
/** A provider whose accounts have not been read yet, the same empty list every time. */
const NO_ACCOUNTS: ProfileChoice[] = [];
const NO_ITEMS: TranscriptItem[] = [];

/**
 * The working line, counting our own driver's withheld thinking for itself.
 * The count moves with nearly every event of a thinking turn, so the screen
 * around the line does not follow it.
 */
function OurWorkingLine({ counting, ...line }: ComponentProps<typeof WorkingLine> & { counting: string | null }) {
  const thought = useThinkingTokens(counting);
  return <WorkingLine {...line} thought={counting ? thought : line.thought} />;
}

const LEFT_PANEL_WIDTH = 'workbench.left-panel-width';
const RIGHT_PANEL_WIDTH = 'workbench.right-panel-width';
/** How wide the diff beside a chat was last dragged (bw-v79ny.4). */
const DIFF_PANE_WIDTH = 'workbench.diff-pane-width';
/** A diff is laid beside the conversation until it would be narrower than this. */
const MIN_DIFF_WIDTH = 420;
/** The diff's width before anybody has dragged it: room for two columns of code. */
const DEFAULT_DIFF_WIDTH = 640;
/** A diff may take all the room the conversation leaves it. */
const MAX_DIFF_WIDTH = 4000;
const MIN_CHAT_WIDTH = 320;

/**
 * Everything one row of a conversation actually says, for going through once
 * to find the addresses in it. Nothing is drawn from this — it is only the list
 * of questions to put to disk before the user looks (bw-khe.13).
 */
function textOfItem(item: TranscriptItem): string[] {
  if (item.kind === 'tool') {
    const asked =
      item.name === 'Bash' && typeof item.input.command === 'string'
        ? String(item.input.command)
        : whatItWasAsked(item.input);
    return [item.title, asked, item.output ?? '', item.diff?.path ?? ''];
  }
  if (item.kind === 'note') return [item.text, item.body ?? ''];
  if (item.kind === 'message' || item.kind === 'thinking' || item.kind === 'notice') return [item.text];
  return [];
}

interface ChatTabProps {
  projectId: string | null;
  projectPath: string | null;
  /** Attach to this existing session instead of offering a new one. */
  openSessionId?: string | null;
  /** The page that shows this chat in a panel of its own. Absent on a project's page. */
  host?: ChatHost;
}

/** A prompt remains editable only until the agent puts anything of its own after it. */
interface RecallablePrompt {
  /** The id the prompt was sent under, which is what Stop takes back. */
  messageId: string;
  text: string;
  images: DraftImage[];
  itemsBeforeSend: Set<string>;
}

/** Whether the agent has begun answering since a prompt was submitted. */
export function agentRespondedSince(items: TranscriptItem[], before: Set<string>): boolean {
  return items.some(
    (item) =>
      !before.has(item.id) &&
      (item.kind === 'thinking' || item.kind === 'tool' || (item.kind === 'message' && item.role === 'assistant')),
  );
}


/**
 * One picker on the composer's row. What it lists is what the session itself
 * announced it can do, so it is never a list of guesses (§7).
 *
 * An option's description belongs to the option, so it is drawn inside the
 * clickable card rather than beside it: the label and the description light up
 * together, and a click anywhere over either one picks that option (bw-xtic.1).
 */
/**
 * The star that says "this is the one I get without asking".
 *
 * One component because there is more than one place to set a default now —
 * the model and effort menus, and the provider and account rows in the
 * new-chat dialog — and a star that looked or behaved differently in one of
 * them would read as a different thing (bw-5ihw.6).
 *
 * Pointer-down rather than click, because in a menu the click lands after the
 * menu has decided to close and takes the pick with it. Enter and Space are
 * answered directly for the same reason, so the keyboard reaches it too.
 */
function DefaultStar({
  on,
  what,
  disabled,
  why,
  testid,
  className,
  segment,
  variant = 'ghost',
  onChoose,
}: {
  on: boolean;
  /** The thing being made default, as the user sees it named. */
  what: string;
  disabled?: boolean;
  /** Why this one cannot be the default, which is said instead of the offer. */
  why?: string | null;
  testid: string;
  className?: string;
  /**
   * Drawn as the second half of a split control rather than a loose icon: the
   * full height of the choice beside it, square on the edge the two share.
   */
  segment?: boolean;
  /** The face of the choice it is attached to, so both halves match. */
  variant?: 'ghost' | 'outline' | 'primary';
  onChoose: () => void;
}) {
  const choose = () => {
    if (!disabled && !why) onChoose();
  };
  return (
    <Tooltip label={why ?? (on ? 'Default' : 'Make default')}>
      <Button
        size={segment ? 'md' : '2xs'}
        mode="icon"
        variant={variant}
        className={className}
        data-testid={testid}
        data-default={on}
        aria-pressed={on}
        disabled={disabled || Boolean(why)}
        aria-label={why ?? (on ? `${what} is the default` : `Make ${what} the default`)}
        onPointerDown={(event) => {
          event.preventDefault();
          event.stopPropagation();
          choose();
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            choose();
          }
        }}
      >
        <Star
          className={cn(
            segment ? 'size-3.5' : 'h-3 w-3',
            // On a filled choice the star is already on the accent, and the
            // accent's own colour on top of it is barely a star at all.
            on && (variant === 'primary' ? 'fill-current' : 'fill-current text-primary'),
          )}
          aria-hidden="true"
        />
      </Button>
    </Tooltip>
  );
}

/**
 * A choice and the star that makes it the default, as one split control: the
 * choice on the left, the star on the right, sharing a height and a border and
 * square where they meet — the shape the sidebar's New Chat button and its
 * chevron already have.
 *
 * The star used to float loose beside the button with a gap on either side, so
 * a row of choices read as scattered icons rather than one control each
 * (bw-ospn.1).
 */
function ChoiceWithStar({
  value,
  chosen,
  disabled,
  why,
  testid,
  star,
  className,
  children,
}: {
  /** What the surrounding `ToggleGroup` hears when this one is taken. */
  value: string;
  chosen: boolean;
  disabled?: boolean;
  /** Why this choice cannot be taken, said on hover over the choice itself. */
  why?: ReactNode;
  testid: string;
  star: { on: boolean; what: string; testid: string; onChoose: () => void };
  /** On the choice half, for the cases that want their words left-aligned. */
  className?: string;
  children: ReactNode;
}) {
  const variant = chosen ? 'primary' : 'outline';
  return (
    // One line between the halves, whichever way round they are painted: a
    // filled choice draws its own, and two outlined ones would otherwise stack
    // their borders into a two-pixel seam.
    <ButtonGroup seam={chosen ? 'line' : 'overlap'}>
      <Tooltip side="bottom" label={why} wrapperClassName="min-w-0 flex-1">
        <ToggleGroupItem
          value={value}
          className={cn('w-full min-w-0 flex-1', className)}
          data-testid={testid}
          disabled={disabled}
        >
          {children}
        </ToggleGroupItem>
      </Tooltip>
      <DefaultStar
        segment
        variant={variant}
        on={star.on}
        what={star.what}
        disabled={disabled}
        testid={star.testid}
        onChoose={star.onChoose}
      />
    </ButtonGroup>
  );
}

export function Picker({
  icon,
  label,
  current,
  currentLabel,
  buttonLabel,
  options,
  testid,
  asleep,
  onPick,
  defaultValue,
  onDefault,
  cannotDefault,
  footer,
}: {
  icon: ReactNode;
  label: string;
  current: string | null;
  /**
   * What to say when the list has no row for what is set. A chat can be running
   * something the list it announced does not offer, and the button then printed
   * the wire id straight at the user (bw-ja9l.11).
   */
  currentLabel?: string | null;
  /** What the button says in place of the picked row's label, when that would not make sense on its own. */
  buttonLabel?: string;
  /**
   * `group` names the band a row belongs to; the menu rules a line wherever it
   * changes. `unavailable` says why a row cannot be picked, and is shown in
   * place of the hint, because why-not is the fact a reader needs first.
   */
  options: { value: string; label: string; hint?: string; group?: string; unavailable?: string; icon?: ReactNode; after?: ReactNode }[];
  testid: string;
  /** No agent is attached. Picks are stored and applied when the next message wakes it. */
  asleep: boolean;
  onPick: (value: string) => void;
  defaultValue?: string | null;
  onDefault?: (value: string) => void;
  cannotDefault?: (value: string) => string | null;
  /** More menu rows under the options, such as submenus for settings that hang off the pick. */
  footer?: ReactNode;
}) {
  const motion = useContext(ChatMotion);
  const iconRef = useArrival<HTMLSpanElement>('setting', `${testid}:${current}`);
  const shown = buttonLabel ?? options.find((o) => o.value === current)?.label ?? currentLabel ?? current ?? label;
  const labelRef = useSizeTransition<HTMLSpanElement>('width', options.length ? shown : null, { scope: motion });
  if (!options.length) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Tooltip label={label}>
          <Button
            variant="ghost"
            size="xs"
            radius="full"
            data-testid={testid}
            data-current={current ?? ''}
            data-asleep={asleep}
            aria-label={label}
            className="gap-1.5 text-muted-foreground hover:text-foreground"
          >
            <span className="inline-flex shrink-0" ref={iconRef}>{icon}</span>
            <span ref={labelRef} className="max-w-[18ch] truncate">{shown}</span>
          </Button>
        </Tooltip>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="max-h-80 w-72 overflow-y-auto" data-testid={`${testid}-menu`}>
        <DropdownMenuLabel>{label}</DropdownMenuLabel>
        {options.map((o, index) => (
          <Fragment key={o.value}>
            {index > 0 && o.group !== options[index - 1].group && <DropdownMenuSeparator />}
            <div className="px-1 py-0.5">
            <div className="flex items-start gap-1">
              <DropdownMenuItem
                data-testid={`${testid}-option`}
                data-value={o.value}
                data-picked={o.value === current}
                data-unavailable={o.unavailable ? true : undefined}
                role="menuitemradio"
                aria-checked={o.value === current}
                disabled={Boolean(o.unavailable)}
                onSelect={() => {
                  if (o.value !== current) motion?.expect('setting', `${testid}:${o.value}`);
                  onPick(o.value);
                }}
                className="group min-w-0 flex-1 items-start gap-2 px-2 py-1.5"
              >
                <PickedMark picked={o.value === current} testid={testid} />
                <span className="flex min-w-0 flex-1 flex-col items-start gap-0.5">
                  <span className={cn('flex max-w-full items-center gap-2 truncate text-sm', o.value === current && 'font-semibold text-foreground')}>{o.icon}{o.label}{o.after}</span>
                  {(o.unavailable ?? o.hint) && (
                    <span
                      data-testid={`${testid}-option-hint`}
                      className="whitespace-pre-line text-pretty text-left text-xs text-muted-foreground group-focus:text-accent-foreground"
                    >
                      {glued(o.unavailable ?? o.hint)}
                    </span>
                  )}
                </span>
              </DropdownMenuItem>
              {onDefault && (
                <DefaultStar
                  on={defaultValue === o.value}
                  what={o.label}
                  why={cannotDefault?.(o.value)}
                  disabled={Boolean(o.unavailable)}
                  testid={`${testid}-default-${o.value}`}
                  className="mt-1"
                  onChoose={() => onDefault(o.value)}
                />
              )}
            </div>
            </div>
          </Fragment>
        ))}
        {footer}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Keeps a change of a chat that does not exist yet, for its first message (fresh-chat-settings.ts). */
type Keep = (command: WbpCommand) => Promise<unknown>;

/**
 * Whether the app approves this chat's tool requests itself.
 *
 * A setting beside the permission mode rather than one of its entries, so it
 * can be on while the chat is in plan mode or any other mode (bw-q8ehk.1).
 * The provider keeps asking as its mode says, and the app presses the
 * once-only allow button. Plans still wait for the user.
 */
export function AutoApprovePicker({
  sessionId,
  on,
  asleep,
  mobile = false,
  keep,
  defaultOn,
  onDefault,
  onError,
}: {
  sessionId: string;
  on: boolean;
  asleep: boolean;
  mobile?: boolean;
  keep?: Keep;
  /** The app's default for new chats, or null where there is none to set. */
  defaultOn: boolean | null;
  onDefault?: (on: boolean) => void;
  onError: (message: string | null) => void;
}) {
  return (
    <Picker
      icon={<CheckCheck className={cn(mobile ? 'h-4 w-4' : 'h-3.5 w-3.5', on && 'text-warning')} />}
      label="Auto-approve"
      testid={`${mobile ? 'mobile-' : ''}auto-approve-picker`}
      current={on ? 'on' : 'off'}
      asleep={asleep}
      options={[
        { value: 'on', label: 'Auto-approve on', hint: 'Automatically approves all tool requests. Plans still need your approval.' },
        { value: 'off', label: 'Auto-approve off', hint: 'Tool requests follow the permission mode.' },
      ]}
      defaultValue={defaultOn === null ? null : defaultOn ? 'on' : 'off'}
      onDefault={onDefault && ((value) => onDefault(value === 'on'))}
      onPick={(value) => {
        onError(null);
        void (keep ?? sendCommand)({ type: 'session.auto-approve', sessionId, on: value === 'on' }).catch((error: unknown) =>
          onError(error instanceof Error ? error.message : String(error)),
        );
      }}
    />
  );
}

/**
 * Where this chat's workers run, or None (docs/designs/orchestrator-workers.md).
 * Saved on the chat by the app, so it can be changed at any time; an idle
 * agent reconnects on its next message to learn its new role.
 */
export function WorkersPicker({
  sessionId,
  choice,
  accounts,
  providers,
  asleep,
  mobile = false,
  keep,
  onError,
}: {
  sessionId: string;
  choice: WorkersChoice | null | undefined;
  accounts: Partial<Record<Provider, ProfileChoice[]>>;
  providers: ProviderInfo[];
  asleep: boolean;
  mobile?: boolean;
  keep?: Keep;
  onError: (message: string | null) => void;
}) {
  const iconSize = mobile ? 'h-4 w-4' : 'h-3.5 w-3.5';
  const options: { value: string; label: string; group?: string; icon?: ReactNode }[] = [{ value: 'none', label: 'None', group: 'none' }];
  for (const option of accountOptions(accounts, providers)) {
    options.push({ value: option.value, label: option.label, group: option.provider, icon: <ProviderIcon provider={option.provider} className={iconSize} /> });
  }
  const current = choice ? `${choice.provider}:${choice.profileId ?? SYSTEM_PROFILE}` : 'none';
  return (
    <Picker
      icon={choice ? <ProviderIcon provider={choice.provider} className={iconSize} /> : <Users className={iconSize} />}
      label="Workers"
      testid={`${mobile ? 'mobile-' : ''}workers-picker`}
      current={current}
      buttonLabel={choice ? `${providerName(providers, choice.provider)} workers` : 'No workers'}
      asleep={asleep}
      options={options}
      onPick={(value) => {
        onError(null);
        const [provider, profileId] = value === 'none' ? [] : value.split(':');
        const workers = provider ? { provider: provider as Provider, profileId } : null;
        void (keep ?? sendCommand)({ type: 'session.workers', sessionId, workers }).catch((error: unknown) =>
          onError(error instanceof Error ? error.message : String(error)),
        );
      }}
      footer={<WorkerModelMenus sessionId={sessionId} choice={choice ?? null} mobile={mobile} keep={keep} onError={onError} />}
    />
  );
}

/** Why the worker model and effort cannot be set yet. */
const NO_WORKERS_YET = 'Choose workers first';

/**
 * The model and effort a chat's workers start on, from what that provider
 * account offered last. Default leaves it to the account's own default.
 */
function WorkerModelMenus({
  sessionId,
  choice,
  mobile,
  keep,
  onError,
}: {
  sessionId: string;
  /** Null while the chat has no workers: the rows show, unavailable. */
  choice: WorkersChoice | null;
  mobile: boolean;
  keep?: Keep;
  onError: (message: string | null) => void;
}) {
  const offered = useOffered(keep ? null : sessionId, choice?.provider, choice?.profileId);
  const provider = choice?.provider;
  const prefix = mobile ? 'mobile-' : '';
  const save = (change: Partial<WorkersChoice>) => {
    onError(null);
    if (!choice) return;
    void (keep ?? sendCommand)({ type: 'session.workers', sessionId, workers: { ...choice, ...change } }).catch((error: unknown) =>
      onError(error instanceof Error ? error.message : String(error)),
    );
  };
  const { makers } = useProviderList();
  const { models, efforts } = modelAndEffortOptions(makers, offered);
  return (
    <>
      <DropdownMenuSeparator />
      <ChoiceSubmenu
        icon={<ModelIcon provider={provider} model={choice?.model ?? null} />}
        label="Worker model"
        name="Model"
        testid={`${prefix}workers-model-picker`}
        current={choice?.model ?? 'default'}
        inline={mobile}
        unavailable={choice ? undefined : NO_WORKERS_YET}
        options={models}
        onPick={(value) => save({ model: value === 'default' ? null : value })}
      />
      <ChoiceSubmenu
        icon={<Gauge />}
        label="Worker effort"
        name="Effort"
        testid={`${prefix}workers-effort-picker`}
        current={choice?.effort ?? 'default'}
        inline={mobile}
        unavailable={choice ? undefined : NO_WORKERS_YET}
        options={efforts}
        onPick={(value) => save({ effort: value === 'default' ? null : value })}
      />
    </>
  );
}


/**
 * Provider-defined session switches belong to the same menu contract as model,
 * effort and mode. Keeping this renderer generic means a newly announced ACP
 * option appears without adding a provider name or another transport-specific
 * branch to the composer.
 */
export function SessionConfigPickers({
  options,
  sessionId,
  asleep,
  mobile = false,
  onError,
}: {
  options: SessionConfigOption[];
  sessionId: string;
  asleep: boolean;
  mobile?: boolean;
  onError: (message: string | null) => void;
}) {
  return options.map((option) => {
    const current = String(option.currentValue);
    const choices = configOptionChoices(option);
    const testName = option.id.replace(/[^a-zA-Z0-9_-]+/g, '-');
    const name = option.name || inWords(option.id);
    // A value alone ("Disabled", "Default") does not say what it is the value
    // of, so the button names the setting too, as "Auto-approve off" does.
    const value = option.type === 'boolean'
      ? (option.currentValue ? 'on' : 'off')
      : choices.find((choice) => choice.value === current)?.label ?? current;
    return (
      <Picker
        key={option.id}
        icon={<SlidersHorizontal className={mobile ? 'h-4 w-4' : 'h-3.5 w-3.5'} />}
        label={name}
        testid={`${mobile ? 'mobile-' : ''}config-${testName}-picker`}
        current={current}
        buttonLabel={option.type === 'boolean' ? `${name} ${value}` : `${name}: ${value}`}
        asleep={asleep}
        options={choices}
        onPick={(selected) => {
          onError(null);
          const value = option.type === 'boolean' ? selected === 'true' : selected;
          void sendCommand({ type: 'session.config-option', sessionId, configId: option.id, value }).catch((error: unknown) =>
            onError(error instanceof Error ? error.message : String(error)),
          );
        }}
      />
    );
  });
}

export function configOptionChoices(option: SessionConfigOption): Array<{ value: string; label: string; hint?: string }> {
  return option.type === 'boolean'
    ? [
        { value: 'true', label: 'Enabled' },
        { value: 'false', label: 'Disabled' },
      ]
    : (option.options ?? []).map((choice) => ({
        value: choice.value,
        label: choice.name,
        hint: choice.description,
      }));
}

/**
 * A full-size image over the chat. Escape or a click outside closes it.
 *
 * Uses the library's dialog in its full-screen variant, so the backdrop, the
 * Escape handling and the scroll lock are the same as every other dialog in
 * the app, rather than a custom backdrop and key listener (bw-dks8.10).
 */
/**
 * The one click back to the newest words.
 *
 * A chat that quietly stops following its own end has to say so, or a reader
 * who scrolled up has no way of knowing anything more was said and no way back
 * but scrolling for it (bw-n6yh). Mounted either way and faded, so it arrives
 * and leaves with the user rather than appearing under their cursor.
 */
function BackToNow({ missed, shown, onClick }: { missed: number; shown: boolean; onClick: () => void }) {
  return (
    <Tooltip label={missed > 0 ? `${missed} new messages — jump to latest` : 'Jump to latest'}>
      <Button
        variant="outline"
        size="sm"
        radius="full"
        data-testid="back-to-now"
        data-shown={shown ? 'yes' : 'no'}
        data-missed={missed}
        aria-hidden={!shown}
        tabIndex={shown ? 0 : -1}
        onClick={(event) => {
          animateAction(event.currentTarget, 'jump-to-latest', [
            { translate: '0 0', opacity: 1 }, { translate: '0 20px', opacity: 0, scale: '.76' },
          ], 190);
          onClick();
        }}
        className={cn(
          'absolute bottom-[calc(1rem+var(--mini-player))] right-4 z-10 shadow-lg transition-all',
          shown ? 'pointer-events-auto opacity-100' : 'pointer-events-none translate-y-2 opacity-0',
        )}
      >
        <ArrowDown className="h-4 w-4" />
        {missed > 0 && (
          <span data-testid="back-to-now-count" className="text-xs font-medium tabular-nums">
            {missed}
          </span>
        )}
      </Button>
    </Tooltip>
  );
}

/** The composer's button for the settings that are not on its row. */
const MORE_SETTINGS = 'More settings';

const CHECKLIST_NOTE: Partial<Record<ChecklistItem['status'], string>> = {
  paused: 'Paused',
  blocked: 'Blocked',
};

/** One plan item under the task being worked on: ticked, missed, or still open. */
function TodoPlanItem({ item }: { item: NonNullable<ChecklistItem['items']>[number] }) {
  const Icon = item.state === 'met' ? Check : item.state === 'missed' ? AlertTriangle : Circle;
  return (
    <li data-testid="todo-plan-item" data-item={item.id} data-state={item.state} className="flex items-start gap-2 text-xs">
      <Icon
        aria-label={item.state === 'met' ? 'Met' : item.state === 'missed' ? 'Not met' : 'Open'}
        className={cn(
          'mt-0.5 h-3.5 w-3.5 shrink-0',
          item.state === 'met' ? 'text-[var(--color-success-accent)]'
            : item.state === 'missed' ? 'text-[var(--color-warning-accent)]' : 'text-muted-foreground',
        )}
      />
      <span className="min-w-0">
        <span className={cn(item.state === 'open' && 'text-muted-foreground')}>{item.text}</span>
        {item.state === 'open' && item.checks?.ran && (
          <span data-testid="todo-plan-item-checks" className="block tabular-nums text-muted-foreground">{tallyLine(item.checks)}</span>
        )}
        {item.state === 'missed' && item.note && (
          <span data-testid="todo-plan-item-note" className="block text-[var(--color-warning-accent)]">{item.note}</span>
        )}
      </span>
    </li>
  );
}

/**
 * The tasks this chat holds, with their live statuses (docs/tasks.md). The
 * task being worked on lists its plan items as they are checked. A row opens
 * the task's detail.
 */
export function TodoPanel({ items, onOpen }: { items: ChecklistItem[]; onOpen?: (number: number) => void }) {
  const allComplete = items.every(finished);
  // A cancelled task is neither done nor still to do, so the count leaves it out.
  const counted = items.filter((item) => item.status !== 'cancelled');
  const done = counted.filter((item) => item.status === 'completed').length;
  // An opened chat is opened to be read: the checklist starts as its one-line
  // header, and the user unfolds it when they want it (bw-i7pg.1).
  const [expanded, setExpanded] = useState(false);
  const wasComplete = useRef(allComplete);
  const tickId = useId();

  useEffect(() => {
    // A plan that becomes active while the chat is open deserves to be seen.
    // Once its last item is checked, it gets out of the transcript's way
    // without disappearing.
    if (allComplete && !wasComplete.current) setExpanded(false);
    if (!allComplete && wasComplete.current) setExpanded(true);
    wasComplete.current = allComplete;
  }, [allComplete]);

  if (!items.length) return null;
  return (
    <Panel data-testid="todo-panel" inset="none" data-expanded={expanded ? 'yes' : 'no'} className="overflow-hidden">
      <Row
        gap="md"
        aria-expanded={expanded}
        aria-controls="active-checklist-items"
        onClick={() => setExpanded((open) => !open)}
        className="min-h-9"
      >
        {expanded ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
        <ListChecks className="h-4 w-4 text-muted-foreground" />
        <span className="text-xs font-medium uppercase tracking-wide text-muted-foreground">Tasks</span>
        {!expanded && !allComplete && (
          <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
            {(['in_progress', 'paused', 'blocked', 'review', 'pending'] as const)
              .map((status) => items.find((item) => item.status === status)?.text)
              .find(Boolean)}
          </span>
        )}
        {counted.length > 0 && (
          <span data-testid="todo-count" className="ml-auto shrink-0 text-xs tabular-nums text-muted-foreground">{`${done} of ${counted.length} done`}</span>
        )}
      </Row>
      {/* A long epic is a list, not a wall: it is capped and scrolls itself
          rather than pushing the transcript off the screen (bw-i7pg.1). */}
      {expanded && <Separator />}
      <ul
        id="active-checklist-items"
        hidden={!expanded}
        className="max-h-[min(16rem,40vh)] space-y-1 overflow-y-auto px-3 py-2"
      >
        {items.map((t) => (
          <li key={t.id} data-testid="todo-item" data-todo-status={t.status} className="text-sm">
            <div className="flex items-center gap-2">
            {/* The agent's tick, not the user's: it shows the state and is
                not a control, so it is kept out of the tab order. The one the
                agent is on is the half-ticked box, pulsing. */}
            {t.status === 'cancelled' ? (
              // Dropped, not done: no tick for it.
              <Ban role="img" aria-label="Cancelled" data-testid="todo-cancelled" className="h-4 w-4 shrink-0 text-muted-foreground" />
            ) : (
              <Checkbox
                checked={t.status === 'completed' ? true : t.status === 'in_progress' || t.status === 'paused' ? 'indeterminate' : false}
                aria-readonly="true"
                aria-labelledby={`${tickId}-${t.id}`}
                tabIndex={-1}
                className={cn(t.status === 'in_progress' && 'animate-pulse')}
              />
            )}
            <Button
              variant="ghost"
              size="inherit"
              data-testid="todo-open"
              onClick={() => onOpen?.(Number(t.id))}
              className="min-w-0 flex-1 justify-start gap-2 rounded-sm text-left font-normal hover:bg-transparent hover:underline focus-visible:ring-2 focus-visible:ring-ring"
            >
            <span
              id={`${tickId}-${t.id}`}
              className={cn(
                'min-w-0 truncate',
                finished(t) && 'text-muted-foreground',
              )}
            >
              {t.text}
            </span>
            {t.stale && (
              <Badge variant="warning" appearance="light" size="sm" data-testid="todo-stale" className="shrink-0"><span>Stale</span></Badge>
            )}
            {/* Its count and where it stands, together at the line's end. */}
            <span className="ml-auto flex shrink-0 items-center gap-2">
            {t.progress && (
              <span
                data-testid="todo-progress"
                aria-label={`${t.progress.met} of ${t.progress.total} met`}
                className="text-xs tabular-nums text-muted-foreground"
              >
                {t.progress.met}/{t.progress.total}
              </span>
            )}
            {/* What waits on the user says so, as the Tasks tab's rows do. */}
            {t.planChange && (
              <Badge variant="warning" appearance="light" size="sm" data-testid="todo-waiting"><span>Plan change</span></Badge>
            )}
            {t.status === 'review' && (
              <Badge variant="primary" appearance="light" size="sm" data-testid="todo-waiting"><span>In review</span></Badge>
            )}
            {CHECKLIST_NOTE[t.status] && (
              <span
                data-testid="todo-note"
                className={cn('text-xs', t.status === 'blocked' ? 'text-[var(--color-warning-accent)]' : 'text-muted-foreground')}
              >
                {CHECKLIST_NOTE[t.status]}
              </span>
            )}
            </span>
            </Button>
            </div>
            {t.items && (
              <ul data-testid="todo-plan-items" aria-label={`#${t.id} plan items`} className="ml-6 mt-1 space-y-0.5">
                {t.items.map((item) => <TodoPlanItem key={item.id} item={item} />)}
              </ul>
            )}
          </li>
        ))}
      </ul>
    </Panel>
  );
}

/** What the message input reads off a keystroke, on either of its two surfaces. */
export type ComposerKey = Pick<KeyboardEvent<HTMLTextAreaElement>, 'key' | 'shiftKey' | 'metaKey' | 'ctrlKey'>;

/** Desktop keeps its quick Enter shortcut; phone keyboards always make a new line. */
export function enterSubmits(event: ComposerKey, mobile = isPhoneScreen()): boolean {
  return event.key === 'Enter' && !event.shiftKey && !mobile;
}

/**
 * Cmd or Ctrl with Enter: send it now, whatever the chat is doing.
 *
 * Enter alone means the safe thing — send an idle chat, hold a working one —
 * so the one keystroke never has to be thought about. This is the other half:
 * the deliberate interruption, and it is deliberately the awkward one to press
 * by accident. No phone test, because a phone with a keyboard attached has
 * this key too, and the button beside the box is what a phone without one
 * uses (bw-r54j.4).
 */
export function enterPushesThrough(event: ComposerKey): boolean {
  return event.key === 'Enter' && !event.shiftKey && (event.metaKey || event.ctrlKey);
}


/**
 * The message input itself: the line, the files it names, and the `/` menu.
 *
 * Its own component, and the ONLY thing on this screen that follows the line
 * character by character. The chat tab above it draws the conversation, the
 * rails, the header and a row of ten pickers, and none of that has anything to
 * do with what is being typed — but while the line was a piece of the tab's
 * own state, every keystroke redrew all of it. On a phone that cost more than
 * a frame, so the letters arrived behind the finger (bw-zez4).
 *
 * The line lives in `drafts.ts` instead, and what reads it is this box and the
 * Send button, each following it on its own. A keystroke now costs the box.
 */
const ComposerBody = memo(function ComposerBody({
  sessionId,
  where,
  disk,
  attached,
  setAttached,
  steerError,
  sendError,
  picker,
  gallery,
  camera,
  typing,
  absorb,
  completeFiles,
  describe,
  onKey,
}: {
  sessionId: string;
  where: Rooted;
  disk: Disk;
  attached: DraftImage[];
  setAttached: Dispatch<SetStateAction<DraftImage[]>>;
  steerError: string | null;
  sendError: string | null;
  picker: RefObject<HTMLInputElement>;
  gallery: RefObject<HTMLInputElement>;
  camera: RefObject<HTMLInputElement>;
  typing: RefObject<ComposerHandle>;
  absorb: (files: FileList | File[] | null, at?: number, source?: 'paste' | 'drop') => Promise<DraftImage[]>;
  completeFiles: Parameters<typeof ComposerEditor>[0]['extra'];
  describe: DescribeReference;
  onKey: (e: ComposerKey) => boolean;
}) {
  const draft = useUnsentLineText(sessionId);
  // Keep the last line by the send controls. Clearing a wrapped draft
  // releases its space at the same rate as the new transcript row moves.
  const composerHeight = useSizeTransition<HTMLDivElement>('height', draft, {
    scope: sessionId, duration: motionDuration.move,
  });
  const setDraft = useCallback<Dispatch<SetStateAction<string>>>(
    (next) => writeUnsentLine(sessionId, next),
    [sessionId],
  );
  /**
   * Every file this message carries, attached or typed, in writing order.
   *
   * Derived rather than stored: the draft is the source of truth for what the
   * message references, and a second list stored alongside it could go stale.
   */
  const tray = useMemo(() => draftFiles(draft, attached, where, disk.real), [draft, attached, where, disk]);
  // A typed `@name` is a file only when disk says it is one, so disk is asked
  // about every name in the line, the way it is asked about the transcript's.
  const askDisk = disk.ask;
  useEffect(() => {
    const asking = findReferences(draft).flatMap((reference) => resolveReference(reference, where) ?? []);
    if (asking.length > 0) askDisk(asking);
  }, [draft, where, askDisk]);
  const isReal = useCallback((reference: FileReference) => {
    const path = resolveReference(reference, where);
    return path !== null && disk.real(path);
  }, [where, disk]);
  const openable = useMemo(() => tray.filter((named) => opens(named.file)), [tray]);
  /** The file that was clicked, while it is open full size. */
  const [opened, setOpened] = useState<ImagePayload | null>(null);
  const remove = (named: DraftFile) => {
    if (named.image) setAttached((all) => all.filter((image) => image.id !== named.image!.id));
    setDraft((text) => withoutFile(text, named));
  };
  const replace = (old: DraftFile, image: ImagePayload) => {
    if (old.image) {
      const { id } = old.image;
      setAttached((all) => all.map((one) => (one.id === id ? { ...image, id } : one)));
      return;
    }
    // A path the user typed names a file on disk, which stays as it is. The
    // marked copy is attached where the path was written.
    const id = imageId();
    setAttached((all) => [...all, { ...image, id }]);
    setDraft((text) => text.slice(0, old.from) + imageMarker(id) + text.slice(old.to));
  };

  return (
    <>
      {/* One list, drawn twice: this strip and the badges inside the box
          are both `draftFiles`, so a path the user typed has a tile and
          a badge, and taking either away takes the characters out of the
          line — which takes the other away with them (bw-oamr.8). */}
      {tray.length > 0 && (
        <div data-testid="attachment-tray" data-attachment-group="" className="mb-2 flex flex-wrap gap-2">
          {tray.map((named) => (
            <AttachmentTile
              key={named.key}
              file={named.file}
              onOpen={() => setOpened(named.file)}
              onRemove={() => remove(named)}
            />
          ))}
        </div>
      )}
      {steerError && (
        <Panel asChild tone="danger" className="mb-2 text-xs text-danger">
          <p data-testid="steer-error">{steerError}</p>
        </Panel>
      )}
      {sendError && (
        <Panel asChild tone="danger" className="mb-2 text-xs text-danger">
          <p data-testid="send-error" className={motionStyles.sendError}>{sendError}</p>
        </Panel>
      )}
      {/* Out of sight rather than `display: none`. A phone browser will not
          open its chooser for a control that was never laid out, so the
          paperclip's click reached nothing and attaching on a phone looked
          simply broken (bw-ad3r.5). The same argument the message input makes
          for its own mirror at composer-editor.tsx. The value is cleared on
          the way out so choosing the same image twice running still
          raises a change event. */}
      {[
        { ref: picker, 'data-testid': 'image-input', multiple: true },
        { ref: gallery, 'data-testid': 'gallery-input', accept: 'image/*', multiple: true },
        // `capture` opens the camera itself: the one of the phone, or the one
        // of the Android app.
        { ref: camera, 'data-testid': 'photo-input', accept: 'image/*', capture: 'environment' as const },
      ].map((input) => (
        <input
          {...input}
          key={input['data-testid']}
          type="file"
          className="sr-only"
          tabIndex={-1}
          aria-hidden
          onChange={(e) => {
            // The files are out of the list once this returns.
            const added = absorb(e.target.files);
            e.target.value = '';
            if (input.ref === camera) void added.then(([photo]) => tellPhotoPlace(photo?.id));
          }}
        />
      ))}
      <div ref={composerHeight} className="flex flex-col justify-end [&>*]:shrink-0">
      <ComposerEditor
        ref={typing}
        value={draft}
        onChange={(text) => {
          setDraft(text);
          // The SAME list back when nothing was taken out of it. A fresh array
          // every keystroke is a fresh value for the chat screen above to
          // follow, and the screen redrew the whole conversation because a
          // character was typed — which is the cost this job is about
          // (bw-zez4).
          setAttached((images) => {
            if (!images.length) return images;
            const kept = new Set(imageIds(text));
            const left = images.filter((image) => kept.has(image.id));
            return left.length === images.length ? images : left;
          });
        }}
        onFiles={absorb}
        images={attached}
        // The badge can hold the image as it was before it was marked.
        onOpenImage={({ id }) => setOpened(openable.find(({ image }) => image?.id === id)?.file ?? null)}
        onKey={onKey}
        extra={completeFiles}
        describe={describe}
        isReal={isReal}
        // No external-session case here: a chat open in another program
        // renders no composer at all, so a disabled one with a message in it
        // is unreachable. The message it used to show also claimed the other
        // program was working, which is what bw-96is.13 removed.
        placeholder="Message the agent…"
        // The frame is the box; the writing area inside it carries no second
        // edge, no shadow and no colour of its own.
        className="w-full leading-6"
      />
      </div>
      {opened && (
        <DraftViewer files={openable} first={opened} onReplace={replace} onRemove={remove} onClose={() => setOpened(null)} />
      )}
    </>
  );
});

/**
 * Send, Send now and Queue.
 *
 * Apart from the row of pickers beside them for the same reason the box is
 * apart from the screen: these three are the only other controls that care
 * what has been typed, and they care only whether anything has been. So they
 * follow that answer rather than the line, and redraw when the box goes from
 * empty to not — twice a message, instead of once a key (bw-zez4).
 */
const SendButtons = memo(function SendButtons({
  sessionId,
  blocked,
  midTurn,
  onSend,
  onHold,
}: {
  sessionId: string;
  blocked: boolean;
  /**
   * Whether the reply is still being written — not whether the chat has
   * anything at all in flight. Send now and Queue only mean something while
   * there is a turn to send into or wait behind (bw-ekpt.1).
   */
  midTurn: boolean;
  onSend: () => void;
  onHold: () => void;
}) {
  /**
   * Whether there is a message to do anything with. One reading for all three
   * buttons, so Send, Send now and Queue can never disagree about whether
   * there is something in the box (bw-r54j.4).
   */
  const afterStop = useArrival<HTMLButtonElement>('stopped', midTurn ? undefined : sessionId);
  const sendable = useTypedSomething(sessionId) && !blocked;
  return (
    <>
      {midTurn && sendable && (
        <Tooltip label="Interrupt and send (Ctrl/Cmd + Enter)">
          <Button
            variant="outline"
            mode="icon"
            size="sm"
            aria-label="Send now"
            data-testid="send-now-button"
            radius="full"
            onClick={onSend}
          >
            <ArrowUp className="h-4 w-4" />
          </Button>
        </Tooltip>
      )}
      {midTurn && sendable && (
        <Tooltip label="Queue message (Enter)">
          <Button
            variant="primary"
            size="sm"
            aria-label="Queue"
            data-testid="queue-button"
            radius="full"
            onClick={onHold}
          >
            <Clock3 className="h-4 w-4" />
            Queue
          </Button>
        </Tooltip>
      )}
      {/* Nothing about external sessions here: such a chat renders no composer at
          all a few lines up, so a second half to this test could never come
          out true. What stops a send while someone else is in there is the
          composer not being drawn at all, which is what the browser checks
          measure (bw-96is.23). */}
      {!midTurn && <SendButton motionRef={afterStop} onClick={onSend} disabled={!sendable} />}
    </>
  );
});

/**
 * The kind filter, reading the rows itself. It counts them, so it has to follow
 * every new one; the bar it sits on does not (bw-j29w).
 */
function ChatKindFilter({ sessionId, off, onChange }: {
  sessionId: string | null;
  off: ReadonlySet<KindId>;
  onChange: (off: ReadonlySet<KindId>) => void;
}) {
  const { items } = useSessionView(sessionId, true);
  return <KindFilter items={items} off={off} onChange={onChange} />;
}

/**
 * The chat toolbar's tools on a phone: one More tools button, so the bar keeps
 * to one row. Message types opens the same panel as the wide screen's filter
 * button, placed against this one.
 */
function PhoneChatTools({ sessionId, off, onChange, projectId, projectPath }: {
  sessionId: string | null;
  off: ReadonlySet<KindId>;
  onChange: (off: ReadonlySet<KindId>) => void;
  projectId: string | null;
  projectPath: string | null;
}) {
  const { items } = useSessionView(sessionId, true);
  const [kindsOpen, setKindsOpen] = useState(false);
  const workflows = useWorkflowMenu(projectId ?? '', projectPath ?? '');
  const canRun = !!projectId && !!projectPath;
  return (
    <>
      <KindFilter
        items={items}
        off={off}
        onChange={onChange}
        open={kindsOpen}
        onOpenChange={setKindsOpen}
        anchor={
          <span className="inline-flex">
            <DropdownMenu onOpenChange={(open) => { if (open && canRun) void workflows.load(); }}>
              <DropdownMenuTrigger asChild>
                <ToolButton
                  icon={<MoreHorizontal />}
                  label="More tools"
                  className={cn('h-10 w-10', off.size > 0 && 'text-primary')}
                  data-testid="chat-more-tools"
                />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" className="w-60">
                <DropdownMenuItem onSelect={() => setKindsOpen(true)}>
                  <ListFilter className="size-4" />
                  Message types
                </DropdownMenuItem>
                {canRun && (
                  <DropdownMenuSub>
                    <DropdownMenuSubTrigger>
                      <Workflow className="size-4" />
                      Run a workflow
                    </DropdownMenuSubTrigger>
                    <DropdownMenuSubContent className="w-56">{workflows.items}</DropdownMenuSubContent>
                  </DropdownMenuSub>
                )}
              </DropdownMenuContent>
            </DropdownMenu>
          </span>
        }
      />
      {workflows.dialog}
    </>
  );
}

/** A message as the message input holds one: its words and its images. */
interface Written {
  draft: string;
  images: DraftImage[];
}

export default function ChatTab({ projectId, projectPath, openSessionId, host }: ChatTabProps) {
  // One set of handlers for every file chip in the conversation, wherever it
  // was drawn: in a message, in a command, or on a tool row's own line.
  const paths = usePathActions();
  const providers = useProviders();
  const hasAccounts = useCallback((provider: Provider) => providerCan(providers, provider, 'accounts'), [providers]);
  const accounted = useMemo(() => providers.map((entry) => entry.provider).filter(hasAccounts), [hasAccounts, providers]);
  const shellRef = useRef<HTMLDivElement | null>(null);
  const [leftWidth, setLeftWidth] = useState(() => rememberedPanelWidth(LEFT_PANEL_WIDTH));
  const [rightWidth, setRightWidth] = useState(() => rememberedPanelWidth(RIGHT_PANEL_WIDTH));
  const [resizingLeft, setResizingLeft] = useState(false);
  const [resizingRight, setResizingRight] = useState(false);
  const [diffWidth, setDiffWidth] = useState(() =>
    rememberedPanelWidth(DIFF_PANE_WIDTH, { fallback: DEFAULT_DIFF_WIDTH, largest: MAX_DIFF_WIDTH }),
  );

  const changeLeftWidth = useCallback((width: number) => {
    setLeftWidth(width);
    localStorage.setItem(LEFT_PANEL_WIDTH, String(Math.round(width)));
  }, []);
  const changeRightWidth = useCallback((width: number) => {
    setRightWidth(width);
    localStorage.setItem(RIGHT_PANEL_WIDTH, String(Math.round(width)));
  }, []);
  /** How wide the chat and its diff have between them, read as it changes. */
  const [splitWidth, setSplitWidth] = useState(0);
  const splitObserver = useRef<ResizeObserver | null>(null);
  const measureSplit = useCallback((node: HTMLDivElement | null) => {
    splitObserver.current?.disconnect();
    splitObserver.current = null;
    if (!node) return;
    setSplitWidth(node.clientWidth);
    splitObserver.current = new ResizeObserver(() => setSplitWidth(node.clientWidth));
    splitObserver.current.observe(node);
  }, []);
  /** Too narrow for both side by side: the diff goes above the conversation instead. */
  const stacked = splitWidth > 0 && splitWidth < MIN_CHAT_WIDTH + MIN_DIFF_WIDTH;
  /** The remembered width, given back only as much as the conversation can spare. */
  const diffBeside = Math.max(MIN_DIFF_WIDTH, Math.min(diffWidth, splitWidth - MIN_CHAT_WIDTH));
  const changeDiffWidth = useCallback((width: number) => {
    setDiffWidth(width);
    localStorage.setItem(DIFF_PANE_WIDTH, String(Math.round(width)));
  }, []);
  const router = useRouter();
  const params = useSearchParams();
  // The address is which chat is open — never a state of this component's own.
  // A chat opened here, a link from a card and the Back button all arrive the
  // same way (docs/designs/app-shell.md §1.7).
  const addressed = openSessionId ?? null;
  // Next hands a changed address back as a transition, which waits for the
  // whole screen of the new chat. A chat picked here is therefore shown from
  // the click until the address has caught up, and the address alone after.
  const [picked, setPicked] = useState<{ id: string | null } | null>(null);
  const sessionId = picked ? picked.id : addressed;
  useLayoutEffect(() => {
    if (picked && whereFrom(new URLSearchParams(window.location.search)).chat === addressed) setPicked(null);
  }, [picked, addressed]);
  const chatAddress = useCallback((id: string | null) => addressWith(params, { tab: 'chat', chat: id, message: null }), [params]);
  // `null` is a real address here: it is the chat screen with no chat on it,
  // which is where a launch that failed has to put them back.
  const open = useCallback(
    // This is a selection inside the current page. A router navigation fetches
    // project.txt before committing the new query, even for a cached chat.
    // Next's native history integration updates useSearchParams without that
    // round trip and keeps Back/Forward and copied chat addresses working.
    (id: string | null) => pushAddress(chatAddress(id), () => { if (!host) setPicked({ id }); }),
    [chatAddress, host],
  );
  /**
   * The chat a click is making, while the server is still making it: the agent
   * it is for, because the screen it stands on says which agent is starting and
   * the sidebar's menu starts one that is not the one selected in the picker
   * (bw-l9cu.1), and the id it will have, because that is what is sent.
   */
  const [starting, setStarting] = useState<{ provider: Provider; id: string } | null>(null);
  // A first message can be written and submitted while the agent starts.
  // Bind the wait to its chat so navigation cannot retarget a pending send.
  const launches = useRef(new Map<string, { ready: Promise<unknown>; submitted: boolean }>());
  const activeChat = useRef(sessionId);
  activeChat.current = sessionId;
  const [startError, setStartError] = useState<string | null>(null);
  const [pickedProvider, setNewProvider] = useState<Provider | null>(null);
  /**
   * What a new chat opens on, as the app holds it. Not local storage: the star
   * that sets this is drawn like the model and effort stars beside it, and
   * those are remembered outside the browser, so a person who sets one here
   * and opens the app on the phone finds the same answer
   * (new-chat-defaults.ts).
   */
  const [newChatDefaults, setNewChatDefaults] = useState<NewChatDefaults>(NO_DEFAULTS);
  /** Nothing chosen and "ask me" are the same state, and always were. */
  const newChatDefault: Provider | 'ask' = newChatDefaults.provider ?? 'ask';
  /**
   * The accounts each provider has, read when the dialog opens. Not at mount: a
   * person who never opens the dialog never needs the answer, and it is two
   * round trips that would otherwise happen on every chat that loads.
   */
  const [accounts, setAccounts] = useState<Partial<Record<Provider, ProfileChoice[]>>>({});
  /** The account selected in the dialog, per provider, until it is closed. */
  const [newProfile, setNewProfile] = useState<Partial<Record<Provider, string>>>({});
  const [starredModels, setStarredModels] = useState<Partial<Record<Provider, DefaultModel>>>({});
  const [effortDefaults, setEffortDefaults] = useState<Partial<Record<Provider, string>>>({});
  const [permissionDefaults, setPermissionDefaults] = useState<Partial<Record<Provider, string>>>({});
  const [composerSettingsOpen, setComposerSettingsOpen] = useState(false);
  const [moreSettingsOpen, setMoreSettingsOpen] = useState(false);
  const availableProvider = firstAvailableProvider(providers);
  // One that cannot start is never the one a new chat opens on, while another can.
  const newProvider = (providerIsAvailable(providers, pickedProvider) ? pickedProvider : availableProvider ?? pickedProvider) ?? '';
  const newProviderInfo = providerInfo(providers, newProvider);
  const newProviderAvailable = newProviderInfo?.available === true;
  const newProviderHasAccounts = hasAccounts(newProvider);
  useEffect(() => {
    let current = true;
    void loadNewChatDefaults()
      .then((now) => current && setNewChatDefaults(now))
      .catch((e: unknown) => current && setStartError(e instanceof Error ? e.message : String(e)));
    return () => { current = false; };
  }, []);
  const setNewChatDefault = useCallback((choice: Provider | 'ask') => {
    const provider = choice === 'ask' ? null : choice;
    // Drawn at once and corrected by the answer. A star that waited for the
    // app before it filled in would look broken on a slow read, and what comes
    // back is what the next tab sees either way.
    setNewChatDefaults((was) => ({ ...was, provider: provider }));
    setStartError(null);
    void saveNewChatProvider(provider)
      .then(setNewChatDefaults)
      .catch((e: unknown) => setStartError(e instanceof Error ? e.message : String(e)));
  }, []);
  const setNewChatProfile = useCallback((provider: Provider, profile: string | null) => {
    setNewChatDefaults((was) => ({
      ...was,
      profiles: { ...was.profiles, [provider]: profile ?? undefined },
    }));
    setStartError(null);
    void saveNewChatProfile(provider, profile)
      .then(setNewChatDefaults)
      .catch((e: unknown) => setStartError(e instanceof Error ? e.message : String(e)));
  }, []);
  /**
   * The account a new chat on `provider` starts on: the starred one, else the
   * system account. A starred account that has since been removed is not used.
   */
  const accountOf = useCallback((provider: Provider) => {
    const starred = newChatDefaults.profiles[provider];
    return starred && (accounts[provider]?.some((one) => one.id === starred) ?? true) ? starred : 'system';
  }, [accounts, newChatDefaults.profiles]);
  /** What went wrong the last time they changed the mode or the model. */
  const [steerError, setSteerError] = useState<string | null>(null);
  /**
   * Star auto-approve for new chats. The app's own setting, kept with the
   * other new-chat defaults, not in any agent's account.
   */
  const setAutoApproveDefault = useCallback((on: boolean) => {
    setNewChatDefaults((was) => ({ ...was, autoApprove: on }));
    setSteerError(null);
    void saveNewChatAutoApprove(on)
      .then(setNewChatDefaults)
      .catch((e: unknown) => setSteerError(e instanceof Error ? e.message : String(e)));
  }, []);
  /** Why the last thing they wrote did not go, if it did not go. */
  const [sendError, setSendError] = useState<string | null>(null);
  /** The queued message with a request in flight, so it is not clicked twice. */
  const [queuedBusyId, setQueuedBusyId] = useState<string | null>(null);
  /** Lines sent and drawn, standing until the server sends its own copy back. */
  const [pendingSends, setPendingSends] = useState<PendingSend[]>([]);
  const [sendingIn, setSendingIn] = useState(sessionId);
  // Discard the previous chat's optimistic rows before committing the next
  // transcript. A passive reset lets them affect its initial measurements.
  if (sendingIn !== sessionId) {
    setSendingIn(sessionId);
    setPendingSends([]);
    setSteerError(null);
    setSendError(null);
  }
  /** The New chat dialog was opened by the Tasks tab's New task button. */
  const taskInNewChat = useRef(false);
  // `where` is the place the user picked. A worktree that does not exist yet
  // is made first and the chat is started in what git says it made, so the
  // chat and the directory can never disagree about where the work is
  // happening (bw-ov7a.3).
  const start = useCallback(async (
    provider: Provider = newProvider,
    where: Where = { kind: 'project' },
    profileId?: string,
    workers?: WorkersChoice | null,
  ) => {
    if (!projectId || !projectPath) return;
    if (!providerIsAvailable(providers, provider)) {
      setStartError(`The ${providerName(providers, provider)} provider is not available in this installation.`);
      return;
    }
    // The chat is named here rather than waited for. Which chat is open is the
    // address and nothing else — the list lights its row from it — so a click
    // that could only move the address once the launch answered left the rail
    // pointing at the chat they had just left, and the new chat's row, which the
    // list shows within a frame of the click, sat there unlit for the whole of
    // the launch (bw-akk9.1). The server takes the name it is given.
    const id = newId();
    // Asked for from the Tasks tab's New task button: the new chat opens with
    // `@task ` waiting in its composer, or the grid cells it was asked for.
    if (taskInNewChat.current) {
      taskInNewChat.current = false;
      startTaskIn(id, takeNewChatLine());
    }
    setStarting({ provider, id });
    setStartError(null);
    // Where to put them back if the launch never happens. A chat that was never
    // made has no screen to leave them on, and the address only has to be put
    // back if it was moved: a worktree that could not be created fails before it.
    const was = sessionId;
    let moved = false;
    try {
      let workingIn: string | null = null;
      if (where.kind === 'existing') workingIn = where.path;
      if (where.kind === 'new') {
        const made = await api.git.newTree(
          projectPath,
          folderName(where.name),
          where.branch.trim(),
          where.create,
          where.create ? where.base : undefined,
        );
        workingIn = made.path;
      }
      open(id);
      moved = true;
      const launch = sendCommand(startingChat(projectId, projectPath, provider, workingIn, profileId, id, workers));
      launches.current.set(id, { ready: launch, submitted: false });
      await launch;
      setStarting((current) => current?.id === id ? null : current);
    } catch (e) {
      setStartError(e instanceof Error ? e.message : String(e));
      setStarting((current) => current?.id === id ? null : current);
      if (moved && !readUnsentLine(id) && !launches.current.get(id)?.submitted && activeChat.current === id) open(was);
    } finally {
      launches.current.delete(id);
    }
  }, [projectId, projectPath, open, newProvider, providers, sessionId]);
  // Any other chat opened underneath the spinner clears it: the list beside it
  // still works and what they pick there wins. The chat being started is not
  // one of those — the address is already on it, from the click.
  useEffect(() => {
    setStarting((made) => (made && made.id === sessionId ? made : null));
  }, [sessionId]);
  // The stream first: it is already connected when a chat is opened, while the
  // chat's own facts are a query away and the box must refuse from the
  // first frame it draws (live.ts, LiveSession.externalId).
  const live = useLiveSessionWhere((s) => s.id === sessionId);
  // session.started confirms the row exists. Subscribe while the provider
  // connects so its first events and the initial snapshot can arrive together.
  const fresh = host?.fresh ?? false;
  const reading = fresh || (starting && !live) ? null : sessionId;
  const loadedView = useSession(reading, { shape: true });
  const ahead = useFreshChatSettings(fresh ? sessionId : null, {
    defaults: newChatDefaults, providers, accountOf, starredModel: starredModels, starredEffort: effortDefaults,
    startMode: host?.startMode, reading: composerSettingsOpen,
  });
  const view = useMemo(() => (fresh ? {
    ...loadedView, ...ahead.view, loading: false,
    menu: { ...loadedView.menu, models: ahead.models, efforts: ahead.efforts, permissionModes: ahead.modes?.map((mode) => mode.id) ?? [] },
  } : loadedView), [fresh, loadedView, ahead.view, ahead.models, ahead.efforts, ahead.modes]);
  const controls = useUsedControls(sessionId, view.snapshotSeq);
  // The session store already selects the cached page or preview by ID.
  // Deferring the ID would replace that page with a blank loading frame.
  const { loading, items: transcript } = view;
  const [movedCount, setMovedCount] = useState(0);
  // Read again when the chat's folder changes under it: an agent, Create task
  // or an @task message can move the chat, not only the folder chip's menu.
  const liveCwd = useLiveSessionWhere((s) => s.id === reading)?.cwd ?? '';
  const factsRead = useSessionFactsRead(reading, `${movedCount}|${liveCwd}`);
  const facts = factsRead?.facts ?? null;
  // A deleted worktree made again, or the chat moved off it, from either the
  // chat box or the Git tab: the folder is read again.
  useEffect(() => {
    const again = (event: Event) => {
      if ((event as CustomEvent<string>).detail === sessionId) setMovedCount((count) => count + 1);
    };
    window.addEventListener(FOLDER_FIXED, again);
    return () => window.removeEventListener(FOLDER_FIXED, again);
  }, [sessionId]);
  const workflowStage = useWorkflowStage(reading);
  // The chat's checklist is the tasks it holds; the project's whole list is
  // read so a task card in the transcript can show any task's status live.
  const projectTasks = useTasks(projectId, null, projectPath);
  const liveTasks = useMemo(() => byNumber(projectTasks.tasks), [projectTasks.tasks]);
  const { data: allWaiting, loaded: waitingLoaded, error: waitingError } = useWaitingState();
  const waitingHere = useMemo(() => waitingInChat(allWaiting, sessionId), [allWaiting, sessionId]);
  const checklist = useMemo(
    () => checklistForTasks(projectTasks.tasks, reading, view.state),
    [projectTasks.tasks, reading, view.state],
  );
  // A checklist row opens that task's detail in the Tasks tab; Back returns here.
  const openTask = useCallback(
    (number: number) => pushAddress(addressWith(params, { tab: 'tasks', task: number, message: null })),
    [params],
  );
  // A follow-up's "Create task" writes into this chat's composer.
  const prefillComposer = useCallback((line: string) => { if (sessionId) prefillChat(sessionId, line); }, [sessionId]);
  // A file the agent named opens from where it is written, the same way. Only
  // ones that are really there: `and/or` and `24/7` are shaped like addresses
  // too, so disk is what decides (bw-khe.13, src/workbench/paths.ts). What a
  // relative name means is decided by the folder THIS chat ran in, and then by
  // the project's own folder: an agent that `cd`s into a subfolder still names
  // files from the top of the project.
  const disk = usePathsOnDisk();
  const where = useMemo<Rooted>(
    () => ({ cwd: facts?.cwd ?? projectPath ?? '', home: disk.home, fallbacks: projectPath ? [projectPath] : [] }),
    [facts?.cwd, projectPath, disk.home],
  );
  const splitPaths = useCallback((text: string) => pathsIn(text, where, disk), [where, disk]);

  // Typing `@` completes the files of the folder THIS chat runs in — the
  // worktree, not the project, the same folder the Git view follows
  // (bw-gr8y.7). The composer reads its `extra` once when it builds itself and
  // the facts that say where the chat is arrive after that, so the menu is
  // handed a way to ask rather than an answer.
  //
  // The same menu offers the project's tasks, every chat and the library's
  // skills beside the files (bw-mi3s.4), so it is told the project and the chat
  // asking as well.
  // Where the user turned tasks off, the @ menu offers no tasks or grids.
  const tasksOn = useTasksOn(projectId);
  const searchIn = useRef<MentionPlace>({ cwd: where.cwd, project: projectPath, projectId, session: sessionId, tasksOff: !tasksOn });
  searchIn.current = { cwd: where.cwd, project: projectPath, projectId, session: sessionId, tasksOff: !tasksOn };
  // And a slash opens the chat's own commands and skills in the same menu
  // (bw-mi3s.5), as this session announced them (§7).
  const commandsNow = useMemo(() => commandFeed(), []);
  const completeFiles = useMemo(() => mentionCompletions(() => searchIn.current, commandsNow), [commandsNow]);
  const menuCommands = view.menu.commands;
  const menuCommandsPending = view.menu.commandsPending === true;
  useEffect(
    () => commandsNow.set({ commands: menuCommands, pending: menuCommandsPending }),
    [commandsNow, menuCommands, menuCommandsPending],
  );

  // Everything the conversation says, gone through once for the addresses in
  // it, so the answers are already back by the time the user looks. Once:
  // each row is read when it is new or changed, not every row on every event.
  const askDisk = disk.ask;
  const scanned = useRef({ where, items: new WeakSet<TranscriptItem>() });
  useEffect(() => {
    if (scanned.current.where !== where) scanned.current = { where, items: new WeakSet() };
    const seen = scanned.current.items;
    const asking = new Set<string>();
    for (const item of transcript) {
      if (seen.has(item)) continue;
      seen.add(item);
      for (const text of textOfItem(item)) for (const p of openableAsks(text, where)) asking.add(p);
    }
    if (asking.size > 0) askDisk(Array.from(asking));
  }, [transcript, where, askDisk]);

  // A chat, a skill, a diff or a task named as a reference is the one
  // reference badge, here and in the box it was written in (bw-mi3s.1).
  const describe = useDescribeReference(view.menu.commands);
  const times = host?.times;
  const baseMentions = useMemo<Mentions>(() => {
    const files = (text: string) => openableIn(text, where, disk);
    const reference = (kind: AtelierKind, id: string) => (
      <ReferenceBadge reference={describe(kind, id)} projectId={projectId} testId={`mention-${kind}`} className="mx-0.5" />
    );
    return {
      split: times ? (text) => timesIn(text, times.until, files) : files,
      ...(times && {
        time: (seconds, text) => (
          <Button variant="ghost" size="inherit" data-reach="own" className="font-medium text-primary underline decoration-dotted underline-offset-4 hover:decoration-solid" onClick={() => times.go(seconds)}>
            {text}
          </Button>
        ),
      }),
      // A badge in the words, the plain link inside code (bw-lolf.1).
      path: (absolute, raw, line, endLine, inCode) => (
        <PathChip absolute={absolute} raw={raw} line={line} endLine={endLine} look={inCode ? 'link' : 'badge'} />
      ),
      reference,
    };
  }, [projectId, where, disk, describe, times]);
  // Both are stored under THIS chat's id, outside this component: leaving the
  // chat for another tab unmounts this whole screen, and switching chats does
  // not unmount it at all (src/workbench/drafts.ts).
  const chatId = sessionId ?? '';
  const motion = useChatMotion(chatId);
  /**
   * The line is followed by the box and the Send button, each on its own, and
   * NOT by this screen: see `ComposerBody`. Everything up here reads it when it
   * acts rather than while it draws, so a keystroke leaves the tab alone.
   */
  const draftNow = useCallback(() => readUnsentLine(chatId), [chatId]);
  const setDraft = useCallback<Dispatch<SetStateAction<string>>>(
    (next) => writeUnsentLine(chatId, next),
    [chatId],
  );
  const [attached, setAttached] = useUnsentImages(sessionId ?? '');
  /** The image being looked at, from the tray or from a message. */
  const [looking, setLookingAt] = useState<{ image: LookableImage; set?: readonly ImagePayload[] } | null>(null);
  const setLooking = useCallback<OnLook>((image, set) => setLookingAt({ image, set }), []);
  /** Which subagent's own conversation is open, by the call that started it. */
  const [openAgent, setOpenAgent] = useState<{ sessionId: string | null; id: string; row?: SubagentRow } | null>(null);
  const selectAgent = useCallback((id: string, row?: SubagentRow) => setOpenAgent({ sessionId, id, row }), [sessionId]);
  /**
   * That agent as it stands now, or nothing.
   *
   * Looked up rather than stored: a chat whose transcript is reloaded loses
   * every row it had, and a pane still storing one of them would be showing a
   * conversation this chat no longer has.
   */
  const agentOpen = useMemo(
    () => openAgent?.sessionId === sessionId
      ? (view.agents.find(a => a.id === openAgent.id) ?? (view.finishedAgentCount ? openAgent.row : null) ?? null)
      : null,
    [openAgent, sessionId, view.agents, view.finishedAgentCount],
  );
  /** The sheet a narrow screen opens the chat list in. */
  const [railOpen, setRailOpen] = useState(false);
  useShutOnNavigation(useCallback(() => setRailOpen(false), []));
  /** The chat list's column on a wide screen, remembered between visits. */
  const [leftOpen, flipLeft] = useLeftRail();
  /** The chat's own column on the right, remembered between visits. */
  const [rightOpen, flipRight] = useRightRail();
  /** Which of the rail's two views it is on, remembered the same way (bw-8dp8.5). */
  const [gitOpen, flipGit] = useGitPanel();
  const [ledgerOpen, setLedgerOpen] = useState(false);
  /** The topic the ledger view is narrowed to, when a topic chip opened it. */
  const [ledgerTopic, setLedgerTopic] = useState<string | null>(null);
  /** Whether that view's diff stands in for the transcript (bw-rx1y.4). */
  const { diffOpen, flipDiff: rememberDiff } = useGitDiff();
  /** Watched, because it decides which of the two rules below applies. */
  const phone = usePhoneScreen();
  // What the bar's two rail buttons name in `aria-controls`: the sheets they
  // open on a phone, which is also how a sheet knows a press on its own door
  // is not a press outside it.
  const chatListId = useId();
  const detailsId = useId();
  // Worker chats this one started, or the chat that started it (docs/designs/orchestrator-workers.md).
  const workerLinks = useWorkerLinks(projectId ?? '', projectPath ?? '', sessionId ?? '');
  /**
   * Whether this chat's diff is on screen (bw-v79ny.4).
   *
   * One switch, and the diff says so itself: it stands in a pane of its own
   * beside the conversation, with its own header and its own close, so nothing
   * else on the screen has to be open for it to be there and nothing else can
   * be hiding it. It used to stand IN the conversation's place and hang off the
   * rail's Git view, so a chat picked from the list seemed not to open at all —
   * it had opened, behind the diff.
   *
   * A phone has no room for two panes, so there the diff still takes the
   * conversation's place, with the way back on the bar and in its header.
   */
  const showDiff = Boolean(sessionId) && diffOpen && !host;
  /** The diff put away: its header's ×, Esc inside it, or the bar's way back on a phone. */
  const closeDiff = useCallback(() => {
    if (diffOpen) rememberDiff();
  }, [diffOpen, rememberDiff]);
  /**
   * The diff button, with the phone's door shut behind it.
   *
   * Pressing "Show diff" from inside the sheet would otherwise leave the sheet
   * standing over the answer it just fetched. Nothing to undo on the way out:
   * the user who puts the diff away wanted the conversation, not the panel
   * they opened it from.
   */
  const showTheDiff = useCallback(() => {
    if (phone && !diffOpen && rightOpen) flipRight();
    rememberDiff();
  }, [phone, diffOpen, rightOpen, flipRight, rememberDiff]);
  /** The file the Git panel last asked the diff to show (bw-pstm.1). */
  const [diffFocus, setDiffFocus] = useState<DiffFocus | null>(null);
  /**
   * The commit the diff pane is showing, or null for the working tree
   * (bw-g6zy.5). One piece of state rather than a mode and a name: there is no
   * such thing as showing a commit without saying which.
   */
  const [openCommit, setOpenCommit] = useState<string | null>(null);
  // Put away, the pick is spent: the diff opened later by its own button must
  // not jump to a file clicked before.
  useEffect(() => {
    if (!showDiff) setDiffFocus(null);
  }, [showDiff]);
  /**
   * A commit in the Git panel, pressed: the diff comes up showing that commit
   * instead of the working tree, and the file pick from before is spent —
   * it named a file in a diff that is no longer on the screen.
   */
  const showCommitInDiff = useCallback(
    (sha: string) => {
      if (phone && rightOpen) flipRight();
      if (!diffOpen) rememberDiff();
      setDiffFocus(null);
      setOpenCommit(sha);
    },
    [phone, diffOpen, rightOpen, flipRight, rememberDiff],
  );
  const mentions = useGitMentions(baseMentions, !host && sessionId ? where.cwd : '', showCommitInDiff);
  const showWorkingTreeInDiff = useCallback(() => setOpenCommit(null), []);
  /**
   * A file's name in the Git panel, clicked: the diff comes up if it was put
   * away, and scrolls to that file. On a phone the sheet is shut on the way in
   * for the same reason `showTheDiff` shuts it.
   */
  const showFileInDiff = useCallback(
    (file: string) => {
      if (phone && rightOpen) flipRight();
      if (!diffOpen) rememberDiff();
      // A file named in the Git panel is a file in the working tree, so
      // asking for one is also asking to come back out of a commit.
      setOpenCommit(null);
      setDiffFocus({ path: file, asked: Date.now() });
    },
    [phone, diffOpen, rightOpen, flipRight, rememberDiff],
  );
  /**
   * A `@diff:` badge, pressed: the address names the change, and the diff
   * comes up on that file, at those lines, out of that commit or out of the
   * working tree (bw-v79ny.1). The ask is dropped from the address once it is
   * answered, the way a search's `message` is.
   */
  const askedDiff = params.get('diff');
  useEffect(() => {
    if (!askedDiff || !sessionId) return;
    router.replace(addressWith(params, { diff: null }));
    const asked = parseDiffId(askedDiff);
    if (!asked) return;
    setLedgerOpen(false);
    if (!gitOpen) flipGit();
    if (phone ? rightOpen : !rightOpen) flipRight();
    if (!diffOpen) rememberDiff();
    setOpenCommit(asked.commit);
    setDiffFocus({ path: asked.path, asked: Date.now(), line: asked.line, endLine: asked.endLine, side: asked.side });
    // Answered once per ask; the switches it reads are what it changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [askedDiff, sessionId]);
  /**
   * Choosing which of the rail's two views is drawn.
   *
   * The remembered switch underneath is a flip rather than a setter, so this
   * flips it only when the strip asks for the view it is not on — pressing the
   * tab you are already reading changes nothing, which is what a tab strip
   * means.
   */
  const pickView = useCallback(
    (next: RailView) => {
      setLedgerOpen(next === 'ledger');
      // A tab picked by hand shows the whole ledger.
      setLedgerTopic(null);
      if (next === 'ledger') return;
      if ((next === 'git') !== gitOpen) flipGit();
    },
    [gitOpen, flipGit],
  );
  /** The ways in that live in this tab, each a full-screen panel. */
  type BadgeSelection = { kind: 'usage' | 'tokens'; current: HTMLButtonElement };
  const [showing, setShowing] = useState<'search' | BadgeSelection | 'new-chat' | 'switch-provider' | 'fork' | null>(null);
  const badge = typeof showing === 'object' ? showing : null;
  const toggleBadge = (kind: BadgeSelection['kind'], button: HTMLButtonElement) =>
    setShowing(previous => typeof previous === 'object' && previous?.current === button ? null : { kind, current: button });
  /**
   * The chat being moved to another provider. The dialog is the New chat one:
   * a chat moves by starting over on the agent and account picked there, with
   * its past handed across (registry.rs, `switch_profile`).
   */
  const [switching, setSwitching] = useState<{ sessionId: string; provider: Provider } | null>(null);
  const [switchError, setSwitchError] = useState<string | null>(null);
  /** The fork whose provider is being chosen, in the same dialog. */
  const [forking, setForking] = useState<ForkSource | null>(null);
  /** Whether a fork is being made. One at a time, however often it is asked for. */
  const [forkPending, setForkPending] = useState(false);
  const forkPendingNow = useRef(false);
  /**
   * Where the next chat will work. Not remembered between chats: a worktree is
   * made for a task, so the place the last chat went is the wrong
   * default for the next one, and the project is the only answer that is right
   * until somebody says otherwise (bw-ov7a.3).
   */
  const [newWhere, setNewWhere] = useState<Where>({ kind: 'project' });
  /** What that choice still needs, as the picker reads it against real git. */
  const [whereMissing, setWhereMissing] = useState<string | null>(null);
  /** Why the accounts could not be loaded, if they could not. */
  const [newAccountsUnread, setNewAccountsUnread] = useState<string | null>(null);
  // Read when the dialog opens, and again each time it opens: an account
  // added in settings while a chat was open is one the next chat can use.
  useEffect(() => {
    if (showing !== 'new-chat' && showing !== 'switch-provider' && showing !== 'fork') return;
    let gone = false;
    setNewAccountsUnread(null);
    void Promise.all(
      accounted.map(async (provider) => {
        const { profiles } = await sendCommand<{ profiles: ProfileChoice[] }>({
          type: 'profiles.list',
          provider,
        });
        return [provider, profiles] as const;
      }),
    )
      .then((pairs) => {
        if (!gone) setAccounts(Object.fromEntries(pairs));
      })
      .catch((e: unknown) => {
        if (!gone) setNewAccountsUnread(e instanceof Error ? e.message : String(e));
      });
    return () => {
      gone = true;
    };
  }, [accounted, showing]);
  const newAccounts = accounts[newProvider] ?? NO_ACCOUNTS;
  const newStanding = useStanding(
    newProviderHasAccounts ? newProvider : null,
    showing === 'new-chat' || showing === 'switch-provider' || showing === 'fork',
  );
  /** The account the chat will start on: the one picked in this dialog, else the provider's own answer (`accountOf`). */
  const newAccount = newProfile[newProvider] ?? accountOf(newProvider);
  /**
   * Open the dialog, on the provider asked for or on the starred one.
   *
   * A starred provider used to skip the dialog altogether and start a chat on
   * the spot. It cannot now: the dialog asks three things — which agent, which
   * account, and where to work — and skipping it would answer two of them
   * silently. A default is what the dialog opens with selected, not a way to skip it
   * (bw-5ihw.6).
   */
  const newChat = useCallback((provider?: Provider) => {
    setNewProvider(provider ?? (newChatDefault === 'ask' ? newProvider : newChatDefault));
    setShowing('new-chat');
  }, [newProvider, newChatDefault]);
  // `newchat=task` is the Tasks tab asking for a new chat to start a task in:
  // the dialog opens, and the address releases the ask so Back and a reload
  // do not open it again. Closing the dialog without starting drops the ask.
  const askedNewChat = params.get('newchat');
  useEffect(() => {
    if (showing === null) taskInNewChat.current = false;
  }, [showing]);
  useEffect(() => {
    if (askedNewChat !== 'task') return;
    taskInNewChat.current = true;
    newChat();
    // `null`, not `window.history.state`: Next ignores a replace carrying its
    // own state, so the screen would keep reading `newchat=task`, the chat
    // started next would be pushed with it, and the dialog would open again.
    window.history.replaceState(null, '', addressWith(params, { newchat: null }));
  }, [askedNewChat, newChat, params]);
  /** Open the dialog on the first other agent a chat can move to. */
  const switchProvider = useCallback((chat: { sessionId: string; provider: Provider }) => {
    const other = providers.find(
      (option) => option.available && cannotMoveTo(option, chat.provider) === null,
    );
    if (other) setNewProvider(other.provider);
    setSwitching(chat);
    setSwitchError(null);
    setShowing('switch-provider');
  }, [providers]);
  const confirmSwitch = useCallback(() => {
    if (!switching) return;
    setSwitchError(null);
    void sendCommand({ type: 'session.profile', sessionId: switching.sessionId, provider: newProvider, profileId: newAccount })
      .then(() => {
        setShowing(null);
        setSwitching(null);
      })
      .catch((error: unknown) => setSwitchError(error instanceof Error ? error.message : String(error)));
  }, [newAccount, newProvider, switching]);
  const moving = showing === 'switch-provider' ? switching : null;
  /**
   * The chat list's handlers, memoized so the list does not re-render while
   * this screen re-renders for every token an agent streams (bw-4slk).
   */
  const openFromList = useCallback((id: string) => confirmMove(chatAddress(id), () => {
    setRailOpen(false);
    // A phone shows one thing at a time, and a chat picked from the list is
    // the thing asked for, so the diff steps aside for it. A wide screen keeps
    // the diff beside it, now showing the picked chat's own checkout.
    if (phone) closeDiff();
    open(id);
  }), [chatAddress, open, phone, closeDiff]);
  /**
   * Fork a chat and open the fork. The server copies the transcript, so this
   * works the same while the chat is working. A message of the user goes into
   * the fork's message input, with its images, to be changed or sent again.
   */
  const fork = useCallback(async (source: ForkSource, to?: { provider: Provider; profileId?: string }) => {
    if (forkPendingNow.current) return;
    forkPendingNow.current = true;
    setForkPending(true);
    const { at } = source;
    const was = activeChat.current;
    // Only a provider that copies the conversation itself takes long enough to say so.
    const shown: { dismiss?: () => void } = {};
    const slow = to ? undefined : setTimeout(() => { shown.dismiss = toast({ title: 'Forking chat…' }).dismiss; }, 400);
    try {
      const { id } = await sendCommand<{ id: string }>({
        type: 'session.fork',
        sessionId: source.sessionId,
        ...(at && { at: at.id }),
        ...to,
      });
      if (at?.role === 'user') {
        const { draft, images } = messageAsDraft(at);
        writeUnsentLine(id, draft);
        await writeUnsentImages(id, images);
      }
      // Another chat opened meanwhile stays open; the fork is in the list.
      if (activeChat.current === was) openFromList(id);
    } finally {
      clearTimeout(slow);
      shown.dismiss?.();
      forkPendingNow.current = false;
      setForkPending(false);
    }
  }, [openFromList]);
  /** Open the dialog on the first other provider the fork can use. */
  const chooseFork = useCallback((source: ForkSource) => {
    const other = providers.find((option) => option.available && option.provider !== source.provider);
    setNewProvider(other?.provider ?? source.provider);
    setForking(source);
    setSwitchError(null);
    setShowing('fork');
  }, [providers]);
  const confirmFork = useCallback(() => {
    if (!forking) return;
    setSwitchError(null);
    fork(forking, { provider: newProvider, ...(newProviderHasAccounts && { profileId: newAccount }) })
      .then(() => {
        setShowing(null);
        setForking(null);
      })
      .catch((error: unknown) => setSwitchError(error instanceof Error ? error.message : String(error)));
  }, [fork, forking, newAccount, newProvider, newProviderHasAccounts]);
  const forkFromList = useCallback((chat: { sessionId: string; provider: Provider }, choose: boolean) => {
    const source = { ...chat, at: null };
    if (choose) return chooseFork(source);
    fork(source).catch((error: unknown) => toast({
      variant: 'destructive',
      title: "Couldn't fork chat",
      description: error instanceof Error ? error.message : String(error),
    }));
  }, [chooseFork, fork]);
  const openSearch = useCallback(() => setShowing('search'), []);
  /**
   * Whether the list also holds the chats an agent started for another chat.
   * Off unless they say otherwise, and remembered, because it is a way of
   * looking rather than a thing to set again each visit.
   */
  const [everything, setEverything] = useState(false);

  useEffect(() => {
    setEverything(localStorage.getItem(EVERY_CHAT) === '1');
  }, []);

  /** Written where it is changed, for the reason spelled out on `flipOpenAll`. */
  const flipEverything = useCallback(() => {
    setEverything((was) => {
      localStorage.setItem(EVERY_CHAT, was ? '0' : '1');
      return !was;
    });
  }, []);
  /**
   * Which kinds of message the conversation draws. Remembered for the browser
   * rather than the chat: it is a way of reading, not a property of one
   * conversation (bw-qdim).
   */
  const [offKinds, setOffKinds] = useState<ReadonlySet<KindId>>(EVERYTHING);

  useEffect(() => {
    const read = () => setOffKinds(remembered());
    read();
    window.addEventListener(DEVICE_PREFERENCES, read);
    return () => window.removeEventListener(DEVICE_PREFERENCES, read);
  }, []);

  /** Written where it is changed, for the reason spelled out on `flipOpenAll`. */
  const changeKinds = useCallback((off: ReadonlySet<KindId>) => {
    remember(off);
    setOffKinds(off);
  }, []);

  /**
   * Where each line on its way is drawn — the transcript's end or the queue —
   * and the pruning that drops one once the server shows it. Kept separate
   * from the rendering below so the swap costs no render of its own: the row
   * that goes and the row that replaces it both come out of this same view.
   */
  const lines = useMemo(
    () => linesInFlight(pendingSends, view.items, view.queued),
    [pendingSends, view.items, view.queued],
  );
  useEffect(() => {
    if (lines.outstanding.length !== pendingSends.length) setPendingSends(lines.outstanding);
  }, [lines.outstanding, pendingSends.length]);

  // Determine current conditions before filtering. Hiding replies must not
  // bring a cleared notice back.
  const current = useMemo(() => currentProviderMessages(transcript), [transcript]);
  const rows = useMemo(() => stillShowing(
    [
      // Each presenter call's widgets as a reply of their own (bw-yh4nu).
      ...withPresented(transcript.filter(worthDrawing)),
      // At the end, which is where a line just sent belongs and where the
      // server's copy of it will land.
      ...lines.sent,
    ],
    offKinds,
    current,
  ), [transcript, offKinds, lines.sent, current]);

  /**
   * The same rows as they are drawn: every system message carrying the family that
   * decides its colour and its mark, and a run of one kind folded into a single
   * chip (bw-jkh2).
   */
  const drawn = useMemo(() => drawnRows(rows, current), [rows, current]);

  /** The pane the conversation scrolls in, which the window keeps the place of. */
  const pane = useRef<HTMLDivElement>(null);
  const typing = useRef<ComposerHandle>(null);
  // A chat opened with `@task ` waiting in it (new-task.ts) is opened to type
  // into. Checked after every render: the box is drawn only once the chat is.
  useEffect(() => {
    if (typing.current && takeComposerFocus(sessionId)) typing.current.focus();
  });
  const picker = useRef<HTMLInputElement>(null);
  const gallery = useRef<HTMLInputElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  /** The POST being accepted; Escape waits for it before sending Stop. */
  const sending = useRef<Promise<{ messageId?: string; queued?: QueuedMessage }> | null>(null);
  /** Names for drawn-but-unsent rows, which only have to be unique on this page. */
  const [recallable, setRecallable] = useState<RecallablePrompt | null>(null);
  /** The same prompt for a key pressed before React has committed the next render. */
  const recallableNow = useRef<RecallablePrompt | null>(null);

  /**
   * Where the user is in the conversation, and whether the newest words are
   * what they are looking at. Everything that follows the end goes through this:
   * the chat used to put its end back in view on every change to the
   * transcript, which is once per word while an answer arrives, so reading
   * history meant being dragged back down over and over (bw-n6yh).
   */
  const { mounted: paneMounted, atBottom: atTheEnd, toTheEnd, stand, onAdjusted, onHeaderResize, paneRef, contentRef } = useStickToBottom(pane);
  const syncPane = useRef<() => void>(null);
  const resizeChecklist = useCallback((delta: number) => {
    onHeaderResize(delta);
    syncPane.current?.();
  }, [onHeaderResize]);
  const edge = useWindowEdge();

  // A search's jump is made once and then dropped from the address, so the
  // history holds the chat and not the match: Back returns to where the chat
  // was last read, which the transcript remembers, not to where it was found.
  const target = params.get('message');
  const arrived = useCallback(() => router.replace(addressWith(params, { message: null })), [router, params]);

  /**
   * The user's place in the conversation, kept across a turn at the diff
   * (bw-rx1y.4).
   *
   * The pane is hidden rather than unmounted for the reason written where it is
   * hidden — the virtualiser's measurements are worth keeping. But a box with
   * no layout box of its own is a box whose scroll offset no browser promises
   * to give back, and being returned to roughly-the-end after reading a diff is
   * exactly the fault this is meant to avoid. So the number is written down on
   * the way out and put back on the way in, before the frame that shows the
   * conversation again is drawn.
   */
  const placeBeforeTheDiff = useRef(0);
  // Only a phone hides the conversation for the diff; beside it, it never moves.
  const diffInPlace = showDiff && phone;
  useLayoutEffect(() => {
    if (diffInPlace) {
      placeBeforeTheDiff.current = pane.current?.scrollTop ?? 0;
      return;
    }
    if (pane.current && placeBeforeTheDiff.current > 0) pane.current.scrollTop = placeBeforeTheDiff.current;
    placeBeforeTheDiff.current = 0;
  }, [diffInPlace]);

  /** The newest row present when they last left the end. */
  const marked = useRef<string | null>(null);
  const wasAtTheEnd = useRef(true);
  /** What has been said since — the number on the way back to now. */
  const [missed, setMissed] = useState(0);

  useEffect(() => {
    const keyOf = (row: (typeof drawn)[number]) => row.row === 'machine'
      ? `machine:${row.id}`
      : `${row.item.kind}:${row.item.id}`;
    const newest = drawn.length === 0 ? null : keyOf(drawn[drawn.length - 1]!);
    if (atTheEnd) {
      marked.current = newest;
      setMissed(0);
    } else if (wasAtTheEnd.current) {
      // The rows present at the exact moment the user leaves the end are
      // history, not arrivals. This also covers a bounded opening page whose
      // final measurements settle during the same frame as the first wheel.
      marked.current = newest;
      setMissed(0);
    } else {
      // Loading an older page prepends rows and must not call those rows new.
      // Anchor the count to the newest row that existed when the user left;
      // only rows after that exact row arrived while they were away.
      const anchor = marked.current === null ? -1 : drawn.findIndex((row) => keyOf(row) === marked.current);
      if (anchor < 0) {
        marked.current = newest;
        setMissed(0);
      } else {
        setMissed(Math.max(0, drawn.length - anchor - 1));
      }
    }
    wasAtTheEnd.current = atTheEnd;
  }, [atTheEnd, drawn]);

  useEffect(() => {
    marked.current = null;
    wasAtTheEnd.current = true;
    setMissed(0);
  }, [sessionId]);

  const busy = isBusy(view.state);
  /**
   * Whether the reply itself is still being written. The message input reads
   * this and not `busy`: a background task the agent started keeps `busy` true after
   * the reply is over, and queueing the user's next message behind work nobody
   * is waiting on made a finished chat look busy (bw-ekpt.1).
   */
  const midTurn = isMidTurn(view.state);
  /** No agent attached: it is drawn, and the first message is what wakes it. */
  const asleep = view.state === 'dormant';

  // Agents differ in their first sign of life (thinking, a tool, or assistant
  // text). Any of them makes the prompt history, not a draft.
  useEffect(() => {
    setRecallable(null);
    recallableNow.current = null;
    sending.current = null;
  }, [sessionId]);
  useEffect(() => {
    if (recallable && agentRespondedSince(view.items, recallable.itemsBeforeSend)) {
      setRecallable(null);
      recallableNow.current = null;
      sending.current = null;
    }
  }, [recallable, view.items]);

  /**
   * Another program on this machine is driving this very conversation: what it
   * does is drawn here as it happens, and typing is what cannot be done. The
   * rule is in running.ts with the rest of the reasoning about live chats.
   */
  const elsewhere = useRunningElsewhere();
  const elsewhereAt = useRunningSaidAt();
  // Empty until one has answered: no provider may be guessed.
  const sessionProvider = starting?.provider ?? live?.provider ?? facts?.provider ?? (fresh ? ahead.provider : null) ?? '';
  const sessionInfo = providerInfo(providers, sessionProvider);
  /** Whether a pick can be starred as the default of the account this chat runs on. */
  const keepsDefaults = providerCan(providers, sessionProvider, 'defaults');
  /** The stop level this chat's account reached, while it is stopped there. */
  const stoppedAt = useStoppedLevel(sessionProvider, view.profile);
  // What a chat can be set to is the server's to say, for a stopped chat as
  // much as a woken one; nothing is made up here while it is on its way
  // (bw-2m8so.1).
  const composer = view.menu;
  const selectedModel = modelRow(composer.models, view.model);
  const modelName = useModelName();
  const modelWords = useModelWords();
  /** Nothing is chosen, and the agent cannot start without it. Any other agent
   *  names the model it uses once it has started. */
  const needsModel = !view.model && composer.models.length > 0 && sessionInfo?.modelToStart === true;
  /** A chat that still needs a model cannot send anything, typed or not, and
   *  nor can a chat whose account is stopped at its usage stop level. */
  const cannotSend = needsModel || stoppedAt !== null;
  const modelDefaults = useMemo<Partial<Record<Provider, string | null>>>(
    () => ({ [sessionProvider]: starredRow(composer.models, starredModels[sessionProvider]) }),
    [composer.models, sessionProvider, starredModels],
  );
  const modelsRevision = useModelsRevision(sessionProvider);
  // The chat's own accounts are needed even on the system account: that is the
  // row from which somebody switches to a named one. Names belong to the
  // account and move when it is renamed, so they are looked up rather than
  // remembered on the chat.
  // The Workers setting lists every agent's accounts, so all are read.
  useEffect(() => {
    const provider = hasAccounts(sessionProvider) && !accounts[sessionProvider]
      ? sessionProvider
      : accounted.find((one) => !accounts[one]);
    if (!provider) return;
    let gone = false;
    void sendCommand<{ profiles?: ProfileChoice[] }>({ type: 'profiles.list', provider })
      .then(({ profiles }) => {
        if (!gone) setAccounts((was) => ({
          ...was,
          [provider]: Array.isArray(profiles) ? profiles : [],
        }));
      })
      .catch((error: unknown) => {
        if (!gone) setSteerError(error instanceof Error ? error.message : String(error));
      });
    return () => {
      gone = true;
    };
  }, [accounted, accounts, hasAccounts, sessionProvider]);
  const sessionAccounts = accounts[sessionProvider] ?? NO_ACCOUNTS;
  const sessionStanding = useStanding(sessionProvider, sessionAccounts.length > 1);
  const sessionProfile = view.profile ?? 'system';
  const sessionProfileLabel = (() => {
    const found = sessionAccounts.find((profile) => profile.id === sessionProfile);
    return found ? accountLabel(found) : view.profile || 'System';
  })();
  // What a "Sign in to continue" line in this transcript signs in: the
  // account this chat runs on, named as the Accounts screen names it.
  const signing = useSignIn();
  const { start: startSignIn, busy: signInBusy, refused: signInRefused, outcome: signInOutcome } = signing;
  const chatAccount = useMemo(() => {
    if (!hasAccounts(sessionProvider)) return null;
    const profile = sessionAccounts.find((p) => p.id === sessionProfile) ?? {
      id: sessionProfile,
      provider: sessionProvider,
      name: sessionProfileLabel,
      system: sessionProfile === 'system',
    };
    return {
      provider: sessionProvider,
      profile,
      start: () => void startSignIn(sessionProvider, profile),
      busy: signInBusy,
      refused: signInRefused,
      outcome: signInOutcome,
    };
  }, [hasAccounts, sessionAccounts, sessionProvider, sessionProfile, sessionProfileLabel, startSignIn, signInBusy, signInRefused, signInOutcome]);
  const keepAhead = ahead.change;
  /** Changes a setting of this chat. One that does not exist yet keeps it for its first message. */
  const steer = useCallback((command: WbpCommand) => {
    setSteerError(null);
    void (fresh ? keepAhead(command) : sendCommand(command))
      .catch((error: unknown) => setSteerError(error instanceof Error ? error.message : String(error)));
  }, [fresh, keepAhead]);
  const switchAccount = useCallback((profileId: string) => {
    if (sessionId) steer({ type: 'session.profile', sessionId, profileId });
  }, [sessionId, steer]);
  /**
   * What to call the chat's account, or nothing at all.
   *
   * An id that no longer names an account — it was deleted after this chat
   * ran — still draws, under the id: the chat did run on something, and a
   * badge that vanished would say it ran on the computer's own account.
   */
  const sessionProfileName =
    !view.profile || !hasAccounts(sessionProvider)
      ? null
      : (accounts[sessionProvider]?.find((p) => p.id === view.profile)?.name ?? view.profile);
  useEffect(() => {
    let current = true;
    // Reading them can start the agent's program, which a chat that does not
    // exist yet does only for its settings.
    if (!keepsDefaults || (fresh && !composerSettingsOpen)) return () => { current = false; };
    void sendCommand<ProviderDefaultsReply>({
      type: 'provider-defaults.read', provider: sessionProvider, profileId: view.profile ?? undefined,
    })
      .then((defaults) => {
        if (!current) return;
        setStarredModels((was) => ({ ...was, [sessionProvider]: defaults.defaultModel ?? undefined }));
        setEffortDefaults((was) => ({ ...was, [sessionProvider]: defaults.effort ?? undefined }));
        setPermissionDefaults((was) => ({ ...was, [sessionProvider]: defaults.permissionMode ?? undefined }));
      })
      .catch((e: unknown) => current && setSteerError(e instanceof Error ? e.message : String(e)));
    return () => { current = false; };
  }, [keepsDefaults, sessionProvider, view.profile, modelsRevision, fresh, composerSettingsOpen]);
  const makeProviderDefault = useCallback((kind: 'model' | 'effort' | 'permission', value: string) => {
    setSteerError(null);
    void sendCommand<ProviderDefaultsReply>({
      type: 'provider-defaults.write', provider: sessionProvider, kind, value, profileId: view.profile ?? undefined,
    }).then((defaults) => {
      setStarredModels((was) => ({ ...was, [sessionProvider]: defaults.defaultModel ?? undefined }));
      setEffortDefaults((was) => ({ ...was, [sessionProvider]: defaults.effort ?? undefined }));
      setPermissionDefaults((was) => ({ ...was, [sessionProvider]: defaults.permissionMode ?? undefined }));
    }).catch((e: unknown) => setSteerError(e instanceof Error ? e.message : String(e)));
  }, [sessionProvider, view.profile]);
  /** The selected provider account's usage limit, never the other provider's. */
  // The usage limit of the account this chat runs on, not of whichever account
  // the server booted with (bw-5ihw.8).
  const plan = usePlanUsage(sessionProvider, view.profile);
  const externalId = conversationOf(live, facts);
  // The stream answers while it spoke last. A running set read on the beat
  // before this chat was opened can name it as somebody else's when the chat
  // was started from here — the process was ours before the server had it
  // written down — and the facts, read after, know that (bw-cwap).
  const isOpenElsewhere = openElsewhere(
    view.state,
    externalId,
    streamStillAnswers(elsewhereAt, factsRead?.at ?? null) ? elsewhere : null,
    facts?.runningElsewhere,
  );
  const ownership = sessionOwnership(view.state, externalId, isOpenElsewhere);
  // What that program is doing, from the stream while it is connected and from
  // the chat's own facts until it has spoken (bw-96is).
  const externalSessions = useExternalSessionMap();
  // Those facts were fetched when this chat was opened and are never fetched
  // again, so they answer for the moment before the stream speaks and for no
  // other. Once it has spoken and gone away they are the oldest thing on the
  // screen, and drawing them would restart the mark and count its seconds from
  // whenever the pane happened to be opened (bw-96is.22).
  const externalSessionsStale = useExternalSessionsStale();
  const said = externalSessions?.get(externalId ?? '') ?? (externalSessions ? null : facts?.externalSession) ?? null;
  const external = !isOpenElsewhere || !externalId ? null : externalSessionsStale ? withoutActivity(said) : said;

  /**
   * When the agent began what it does now, from the real event/server start
   * timestamp rather than local component mount time, so switching chats or
   * reloading never resets elapsed time to 0s.
   */
  const liveBusySince = live?.busySince ? Date.parse(live.busySince) : NaN;
  const busySince = counting(view.state)
    ? (view.stateSince ?? (Number.isFinite(liveBusySince) && liveBusySince > 0 ? liveBusySince : null))
    : null;
  /**
   * When the whole turn began — the quiet second number, also anchored to the
   * real turn start timestamp rather than local mount time.
   */
  const turnSince = busy ? view.turnSince : null;
  /**
   * The shared activity reading used by the transcript footer and composer.
   * A chat open in an external session uses that session's own status; ours
   * uses our own driver's status.
   */
  const state = chatState({
    state: view.state,
    label: view.stateLabel,
    detail: view.stateDetail,
    call: view.stateCall,
    since: busySince,
    turnSince,
    externalSession: isOpenElsewhere
      ? (external ?? {
          id: externalId ?? '',
          client: facts?.origin === 'terminal' ? 'terminal' : 'program',
          doing: 'working',
          since: null,
        })
      : null,
    // Whether anything has ever been said in this one. Only the stream knows —
    // the fold's own first reading is `starting` for a chat being woken and for
    // a chat made a second ago alike — so without a row from it we do not know,
    // and a chat we do not know about is read exactly as it always was.
    spokenIn: live ? live.lastSpokeAt !== null : true,
  });

  // The call in flight, whoever is making it: our own driver's, or — since the
  // record's tail is rendered as it is written (bw-jaoz.5), the external session's.
  const inFlight = view.items.find((it) => it.kind === 'tool' && it.status === 'running');
  // Said in the present, because this line is what a reader watches while the
  // command runs, and said off the same arguments the row above it reads — so
  // the two name the same thing in the same words (bw-7ks.24.6).
  const running =
    inFlight?.kind === 'tool'
      ? {
          title: inFlight.name === 'Bash' && typeof inFlight.input.command === 'string'
            ? inFlight.input.command
            : whileItRuns(whatItRan(inFlight.name, inFlight.input, inFlight)?.said ?? inFlight.title),
          seconds: inFlight.seconds,
          startedAt: inFlight.startedAt,
        }
      : null;
  /** The turn under the last message, in the words of whoever owes it. */
  const atWork = workingLine({
    busy,
    label: view.stateLabel,
    since: busySince,
    waiting: view.state === 'waiting_permission',
    // Read live by the line itself (`OurWorkingLine`), not off the shape.
    thought: 0,
    state,
    running,
    // Measured in this project, by the sidecar watching runs begin and end. Only
    // the bar reads it, and only while compacting (bw-jaoz.14.9).
    typicalMs: external?.typicalMs ?? null,
  });
  const showWorking = !!atWork && !starting && !loading;
  // Include the gap in the transition. A fast reply can replace this line
  // before the send animation has finished, or even before the next paint.
  const statusHeight = useSizeTransition<HTMLDivElement>('height', showWorking, {
    scope: loading ? null : sessionId, delay: showWorking ? 100 : 0,
  });

  /**
   * What a keystroke in the message input means to the CHAT, once the `/` menu
   * has had its say (`ComposerBody`).
   *
   * One reading for both surfaces the box has — the drawn line and the form
   * control underneath it (`composer-editor.tsx`) — because the answer to Enter
   * cannot depend on which of them the key arrived at. True means the chat has
   * dealt with it and nothing else may.
   */
  function composerKey(e: ComposerKey): boolean {
    if (e.key === 'Escape' && recallableNow.current) {
      void recallLastPrompt();
      return true;
    }
    // Ahead of the plain Enter below, which would otherwise take this too:
    // both are Enter without Shift, and only this one says push it through.
    if (enterPushesThrough(e)) {
      void submit();
      return true;
    }
    if (enterSubmits(e)) {
      // One key, one meaning: give it to the chat if the chat is free, and
      // hold it if a reply is still being written. Nothing the user types is
      // ever thrown at a turn in progress unless they asked for that — but a
      // background task the agent started is not a turn in progress, and does not hold
      // anything back (bw-ekpt.1).
      void (midTurn ? hold() : submit());
      return true;
    }
    return false;
  }

  /** Hands a message to whoever carries this chat's messages. */
  async function carry<T>(message: ChatMessage): Promise<T> {
    if (!host) {
      const launch = launches.current.get(message.sessionId);
      if (launch) {
        launch.submitted = true;
        await launch.ready;
      }
      return sendCommand<T>(message);
    }
    const answer = (await host.send(message, fresh ? ahead.settings : undefined)) as T;
    if (fresh) forgetFreshChatSettings(message.sessionId);
    return answer;
  }

  /**
   * Send what is in the box — or, for a message sent again from its menu,
   * what that message contained (bw-drvtr.2). A message sent again goes the same
   * way as one typed, but leaves whatever is in the box alone.
   */
  async function submit(given?: Written) {
    // The words and the images come out of the draft together: each image
    // carries where its badge sat, so the sent message can draw it there.
    const draft = given ? given.draft : draftNow();
    const files = given ? given.images : attached;
    const { text, images } = promptFromDraft(draft, files);
    if ((!text && files.length === 0) || !sessionId) return;
    if (stoppedAt !== null || (starting && pendingSends.length)) return;
    if (cannotSend) {
      setSendError('Choose a model before sending.');
      return;
    }
    // Drawn before it is sent, under the id the server will record it by.
    const messageId = newId();
    const pending = { messageId, text: draft, images, itemsBeforeSend: new Set(view.items.map((item) => item.id)) };
    // A message sent again from its menu is not offered back: recalling puts
    // its words over whatever is in the box, and the box was never its own.
    // Nor is the one before it, which is no longer the last one sent.
    recallableNow.current = given ? null : pending;
    setRecallable(given ? null : pending);
    motion.expect('sent', messageId);
    setPendingSends((prev) => [...prev, { id: messageId, text, images, at: Date.now() }]);
    if (!given) {
      setDraft('');
      setAttached([]);
    }
    setSendError(null);
    // An `@task` message carries where its task is worked on (work-in.tsx).
    const workIn = ASKS_FOR_TASK.test(text) ? workInNow(composerWorkInKey(sessionId)) : undefined;
    try {
      const sent = carry<{ messageId?: string; queued?: QueuedMessage }>({
        type: 'prompt.send',
        sessionId,
        messageId,
        text,
        images,
        ...(workIn ? { workIn } : {}),
        ...(files.length ? { parts: promptParts(draft, files) } : {}),
        takeover: ownership.kind === 'elsewhere',
      });
      sending.current = sent;
      const answer = await sent;
      if (workIn) forgetWorkIn(composerWorkInKey(sessionId));
      if (answer?.queued && activeChat.current === sessionId) {
        // Sent into a turn, so the server keeps it, pushed, until that turn
        // has ended for it (registry.rs, `send_now`). It stays drawn as sent;
        // what goes is the offer to recall it, which the turn's end answers.
        setRecallable(null);
        recallableNow.current = null;
        sending.current = null;
      }
    } catch (e) {
      // The server can refuse this: another program took the conversation over
      // between the box unlocking and the send, or the screen's own copy of who
      // is working was stale (bw-dmxj.12). Either way what they wrote is theirs, and
      // it goes back in the box they wrote it in rather than into the void.
      if (!given) {
        setDraft(draft);
        setAttached(images);
      }
      // And the line drawn for it goes with the text: a refused send leaves
      // nothing standing in the transcript that the server never accepted.
      if (activeChat.current !== sessionId) return;
      setPendingSends((prev) => prev.filter((sent) => sent.id !== messageId));
      setRecallable(null);
      recallableNow.current = null;
      sending.current = null;
      setSendError(e instanceof Error ? e.message : String(e));
    }
  }

  /**
   * Hold what was written instead of interrupting the turn with it.
   *
   * The message goes to the server rather than into a list on this page: a
   * queue kept here would be gone on the next reload and invisible in the
   * other window the same chat is open in. What comes back is the
   * `prompt.queued` event, which is what draws it (bw-r54j.1).
   */
  async function hold(given?: Written) {
    const draft = given ? given.draft : draftNow();
    const carried = given ? given.images : attached;
    const { text, images } = promptFromDraft(draft, carried);
    if ((!text && carried.length === 0) || !sessionId) return;
    const written = draft;
    if (!given) {
      setDraft('');
      setAttached([]);
    }
    setSendError(null);
    const messageId = newId();
    motion.expect('queued', messageId);
    try {
      await carry({
        type: 'prompt.queue',
        sessionId,
        messageId,
        text,
        images,
        ...(carried.length ? { parts: promptParts(written, carried) } : {}),
      });
    } catch (e) {
      // Refused the same way a send is refused, and answered the same way:
      // what they wrote goes back in the box they wrote it in.
      if (!given) {
        setDraft(written);
        setAttached(carried);
      }
      setSendError(e instanceof Error ? e.message : String(e));
    }
  }

  // What a message's own menu can do to this chat (bw-drvtr.2). Read through
  // a ref so the value handed to every row never changes: the rows are
  // remembered, and a new value each render would draw all of them again.
  const forkHere = (at: Message, choose: boolean) => {
    if (!sessionId) return;
    const source = { sessionId, provider: sessionProvider, at };
    if (choose) return chooseFork(source);
    setSendError(null);
    fork(source).catch((e: unknown) => setSendError(`Couldn't fork chat. ${e instanceof Error ? e.message : String(e)}`));
  };
  const replying = useRef({ submit, hold, midTurn, setDraft, setAttached, typing, projectId, sessionId, forkHere });
  replying.current = { submit, hold, midTurn, setDraft, setAttached, typing, projectId, sessionId, forkHere };
  const replies = useMemo<MessageReplies>(() => {
    /** After what is already written, never over it. */
    const add = (text: string, action: 'edit-prompt' | 'quote') => {
      const { setDraft: write, typing: box } = replying.current;
      box.current?.expectInsertion(text, action);
      write((written) => (written.trim() ? `${written.replace(/\s+$/, '')}\n\n${text}` : text));
      box.current?.focus();
    };
    return {
      // Sent the way Enter sends: queued when a reply is still being written.
      resend: (draft, images) => {
        const now = replying.current;
        void (now.midTurn ? now.hold({ draft, images }) : now.submit({ draft, images }));
      },
      edit: (draft, images) => {
        add(draft, 'edit-prompt');
        replying.current.setAttached((carried) => [...carried, ...images]);
      },
      quote: (text) => add(quoted(text), 'quote'),
      fork: (item, choose) => replying.current.forkHere(item, choose),
      linkTo: (messageId) => {
        const { projectId: project, sessionId: chat } = replying.current;
        return `/project?id=${encodeURIComponent(project ?? '')}&tab=chat&chat=${encodeURIComponent(chat ?? '')}&message=${encodeURIComponent(messageId)}`;
      },
    };
  }, []);

  /** Send a queued message now, interrupting whatever the chat is doing. */
  async function pushQueued(message: QueuedMessage) {
    if (!sessionId) return;
    setQueuedBusyId(message.id);
    setSendError(null);
    try {
      motion.expect('sent', message.id);
      await sendCommand({
        type: 'prompt.push',
        sessionId,
        queuedId: message.id,
        takeover: ownership.kind === 'elsewhere',
      });
    } catch (e) {
      setSendError(`Message is still queued. ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      setQueuedBusyId(null);
    }
  }

  /** Delete a queued message. */
  async function dropQueued(message: QueuedMessage) {
    if (!sessionId) return;
    setQueuedBusyId(message.id);
    setSendError(null);
    const rows = pane.current?.closest('[data-drop-target]')?.querySelectorAll<HTMLElement>('[data-queued-id]');
    const node = Array.from(rows ?? []).reverse().find(row => row.dataset.queuedId === message.id);
    const remove = prepareExit(node, 'delete-queued', [
      { opacity: 1 }, { translate: '-36% 0', rotate: '-3deg', opacity: 0 },
    ]);
    try {
      await sendCommand({ type: 'prompt.drop', sessionId, queuedId: message.id });
      remove?.();
    } catch (e) {
      setSendError(e instanceof Error ? e.message : String(e));
    } finally {
      setQueuedBusyId(null);
    }
  }

  /**
   * Move a queued message back into the message input.
   *
   * Editing is dropping and rewriting, so there is no second way for a message
   * to be changed: whatever is in the box is what will be sent, and a message
   * being edited is no longer in the queue to go out from under the cursor.
   * Anything already written is kept in front of it rather than overwritten.
   * Its attachments come back with it, each badge where it sat; the message
   * has left the queue, so anything not put back here is lost.
   */
  async function editQueued(message: QueuedMessage) {
    if (!sessionId) return;
    setQueuedBusyId(message.id);
    setSendError(null);
    try {
      await sendCommand({ type: 'prompt.drop', sessionId, queuedId: message.id });
      const { draft, images } = messageAsDraft(message);
      setDraft((written) => (written.trim() ? `${written.replace(/\s+$/, '')}\n${draft}` : draft));
      setAttached((carried) => [...carried, ...images]);
      typing.current?.focus();
      typing.current?.expectInsertion(draft, 'edit-queued');
    } catch (e) {
      setSendError(e instanceof Error ? e.message : String(e));
    } finally {
      setQueuedBusyId(null);
    }
  }

  /** Stop an unanswered turn and put its exact input back under the cursor. */
  async function recallLastPrompt() {
    if (!recallableNow.current || !sessionId) return;
    const pending = recallableNow.current;
    setRecallable(null);
    recallableNow.current = null;
    setDraft(pending.text);
    typing.current?.expectInsertion(pending.text, 'recall');
    setAttached(pending.images);
    // If the server's copy has already replaced the drawn line there is
    // nothing outstanding here, and `message.retracted` takes the real row.
    setPendingSends((prev) => prev.filter((line) => line.id !== pending.messageId));
    setSendError(null);
    typing.current?.focus();
    try {
      await sending.current;
      await sendCommand({ type: 'session.stop', sessionId, retractMessageId: pending.messageId });
      sending.current = null;
    } catch (e) {
      setSendError(`Prompt restored, but the turn could not be stopped. ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  /**
   * Files arrive by paste, by drop, or from the phone's own chooser; all three
   * land in the same tray, whatever kind of file they are.
   *
   * Any file at all can be attached. There used to be two hand-written lists of
   * extensions here — one of images, one of things readable as words — and a
   * file in neither was announced as having nowhere to go in a message and
   * dropped. A video, an audio recording, a PDF, a zip, a spreadsheet: all of
   * them are files a person may reasonably want to hand an agent, and none of
   * them were takeable. Now the file is kept by the store under a name, the
   * name is what travels, and the only thing that can turn one down is its size
   * (`whyNot`), which is said out loud.
   *
   * A text file goes in as a badge like everything else rather than being
   * unrolled into the message input as a fenced block. The block was the only way
   * to get a file to an agent back when nothing but an image could be carried;
   * with a name on disk there is no longer any reason for the user's own
   * sentence to be buried under the contents of a file they can already see the
   * name of.
   *
   * A file that fails to read or that the store will not keep is said out loud
   * too, rather than left as an unhandled rejection.
   *
   * Returns the files that were attached.
   */
  async function absorb(files: FileList | File[] | null, at = typing.current?.cursor() ?? draftNow().length, source?: 'paste' | 'drop'): Promise<DraftImage[]> {
    const chosen = Array.from(files ?? []);
    if (!chosen.length) return [];
    // The subagent's own window covers what is said at the message input.
    const refuse = (why: string) => (agentOpen ? toast({ title: "Couldn't attach file", description: why, variant: 'destructive' }) : setSendError(why));
    const refused = chosen.map((file) => whyNot(file)).filter((why): why is string => why !== null);
    const taking = chosen.filter((file) => whyNot(file) === null);
    if (refused.length) refuse(refused.join(' '));
    if (!taking.length) return [];
    let read: DraftImage[];
    try {
      read = await Promise.all(
        taking.map(async (file) => ({ ...(await readAndKeep(file)), id: imageId() })),
      );
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      refuse(agentOpen ? why : `Couldn't attach file. ${why}`);
      return [];
    }
    if (!refused.length) setSendError(null);
    // Only one tile travels when several files arrive together.
    if (read[0]) motion.expect('attachment', read[0].id, source === 'drop' ? 'attachment' : source === 'paste' ? 'pasted' : 'picked');
    setAttached((prev) => [...prev, ...read]);
    // The badge goes into the box rather than beside it, so it sits where it
    // belongs in the sentence the user is writing (bw-ad3r.7).
    const markers = read.map((image) => imageMarker(image.id)).join(' ');
    setDraft((was) => `${was.slice(0, at)}${markers}${was.slice(at)}`);
    return read;
  }
  // Steady identities so the memoized composer and send buttons skip the
  // redraw every streamed word gives this shell.
  const composerKeySteady = useSteadyCallback(composerKey);
  const absorbSteady = useSteadyCallback(absorb);
  const addImage = useSteadyCallback(async (file: File) => {
    const added = await absorb([file]);
    if (added.length === 0) return;
    // The subagent's own window covers the message input.
    if (agentOpen) toast({ title: 'Added to message' });
    // On a phone the focus would bring up the keyboard, over the conversation.
    else if (!isTouchScreen()) typing.current?.focus();
  });
  /** Null where there is no message input to put an image in. */
  const addsImages = ownership.kind === 'elsewhere' || facts?.folderMissing ? null : addImage;
  const submitSteady = useSteadyCallback(() => void submit());
  const holdSteady = useSteadyCallback(() => void hold());

  // The rail reads the rows only to follow the subagents it lists.
  const railItems = view.agents.length > 0 ? view.items : NO_ITEMS;
  const pushQueuedSteady = useSteadyCallback((message: QueuedMessage) => void pushQueued(message));
  const editQueuedSteady = useSteadyCallback((message: QueuedMessage) => void editQueued(message));
  const dropQueuedSteady = useSteadyCallback(dropQueued);

  // The parts of the screen that do not render the conversation, each memoized
  // until something it shows changes. They are all written inside this
  // one component, so without this every new row of the transcript ran every
  // toolbar, rail, picker and dialog on the screen again (bw-j29w).
  const barLead = useMemo(() => (
    <>
      <TabLead tab="chat">
        <ToolButton
          icon={phone || leftOpen ? <PanelLeftClose /> : <PanelLeft />}
          label={phone ? 'Chats' : leftOpen ? 'Hide chats' : 'Show chats'}
          data-testid="chat-rail-toggle"
          data-collapsed={!leftOpen}
          aria-controls={chatListId}
          onClick={() => (phone ? setRailOpen((v) => !v) : flipLeft())}
        />
      </TabLead>
    </>
  ), [chatListId, flipLeft, leftOpen, phone]);

  const barTools = useMemo(() => (
    <>
      <TabTools tab="chat">
        {/* Search, "everything" and New Chat used to live here; they moved into
            the list they act on (bw-81wt.5). What is left is the kind filter,
            which reaches into this transcript rather than the list beside it.
            The way into the column on the right is not here: it is a door, and
            a door belongs on the side it opens (bw-81wt.29). */}
        {phone ? (
          <PhoneChatTools sessionId={reading} off={offKinds} onChange={changeKinds} projectId={projectId} projectPath={projectPath} />
        ) : (
          <>
            <ChatKindFilter sessionId={reading} off={offKinds} onChange={changeKinds} />
            {projectId && projectPath && <WorkflowsToolButton projectId={projectId} projectPath={projectPath} />}
          </>
        )}
      </TabTools>
    </>
  ), [changeKinds, offKinds, reading, projectId, projectPath, phone]);

  const barTrail = useMemo(() => (
    <>
      <TabTrail tab="chat">
        {/* The one press back to the conversation, and only on a phone.
            Everywhere else the diff is put away with the same button that asked
            for it, standing open in the rail beside it. A phone has shut that
            rail to read the diff at all (bw-e3dw.14), so the way back has to be
            on the bar — the same rule the rails themselves follow: a door
            belongs on the side it opens, not two panels deep inside it. */}
        {showDiff && (
          <ToolButton
            icon={<MessageSquare />}
            label="Back to chat"
            className="md:hidden"
            data-testid="chat-diff-back"
            onClick={closeDiff}
          />
        )}
        {/* The Git button used to stand here, beside the rail's own door. It
            opened the rail AND chose what was in it, which is two jobs on a bar
            with room for neither — what the project has changed is a view of
            that column, so it is now a tab inside it (bw-rpgh.4). */}
        {sessionId && (
          <ToolButton
            icon={rightOpen ? <PanelRightClose /> : <PanelRight />}
            label={rightOpen ? 'Hide chat details' : 'Show chat details'}
            emphasis={rightOpen ? 'loud' : 'quiet'}
            data-testid="chat-right-rail-toggle"
            data-open={rightOpen}
            aria-controls={detailsId}
            onClick={flipRight}
          />
        )}
      </TabTrail>
    </>
  ), [closeDiff, detailsId, flipRight, rightOpen, sessionId, showDiff]);

  const panels = useMemo(() => (
    <>
      {showing === 'search' && <SearchPanel projectId={projectId} projectPath={projectPath} onClose={() => setShowing(null)} />}
      {badge?.kind === 'usage' && <UsageView anchor={badge} provider={sessionProvider} profile={view.profile} onClose={() => setShowing(null)} />}
      {badge?.kind === 'tokens' && sessionId && (
        <TokenView anchor={badge} sessionId={sessionId} onClose={() => setShowing(null)} />
      )}
      <Dialog
        open={showing === 'new-chat' || showing === 'switch-provider' || showing === 'fork'}
        onOpenChange={(opened) => {
          if (opened) return;
          setShowing(null);
          setSwitching(null);
          setForking(null);
        }}
      >
        <DialogContent
          className="sm:max-w-md"
          data-testid={moving ? 'switch-provider-dialog' : showing === 'fork' ? 'fork-dialog' : 'new-chat-provider-dialog'}
        >
          <DialogHeader>
            <DialogTitle>{moving ? 'Switch provider' : showing === 'fork' ? 'Fork chat' : 'New chat'}</DialogTitle>
            {/* Said to a screen reader and to nobody else: the three headings
                below already name what the dialog is asking, and a sentence
                repeating them was one more line to read past (bw-ospn.3). */}
            <DialogDescription className="sr-only">
              {moving
                ? 'Choose the agent and the account this chat continues on.'
                : showing === 'fork' ? 'Choose the agent and the account the new chat continues on.'
                : 'Choose the agent, the account and the worktree this chat starts on.'}
            </DialogDescription>
          </DialogHeader>
          {/* Why a choice is grey, on the choice itself and only while the
              reader is asking about it. Standing under the buttons it read as
              an error the chooser had already made — three lines of it, before
              anybody had touched anything — for a fact that matters to whoever
              wants that one agent (bw-uyk2.1). The label still reaches a reader
              who cannot hover: the wrapper takes focus, so the keyboard opens
              it too, which is what the standing text was there for (bw-u6cl.9).
              The wrapper is what carries the label, because a disabled button
              takes no pointer events and so is never hovered at all. */}
          <div className="flex flex-col gap-2" data-testid="new-chat-agents">
          <SectionHeading>Agent</SectionHeading>
          <ToggleGroup
            type="single"
            variant="outline"
            size="md"
            className="grid grid-cols-2 gap-2"
            aria-label="Agent"
            value={newProvider}
            onValueChange={(provider) => setNewProvider(provider as Provider)}
          >
            {/* The star means what it means in the model and effort menus:
                this is the one the dialog opens with selected. It replaced a
                checkbox in the footer that could only ever speak for
                whichever provider happened to be selected. */}
            {providers.map((option) => (
              <ChoiceWithStar
                key={option.provider}
                value={option.provider}
                chosen={newProvider === option.provider}
                disabled={!option.available || (moving !== null && cannotMoveTo(option, moving.provider) !== null)}
                why={
                  !option.available ? (
                    <>
                      <span className="font-medium">{option.name}</span>: {whyUnavailable(option)}
                    </>
                  ) : moving ? cannotMoveTo(option, moving.provider) : null
                }
                testid={`new-chat-provider-${option.provider}`}
                star={{
                  on: newChatDefault === option.provider,
                  what: option.name,
                  testid: `new-chat-provider-default-${option.provider}`,
                  onChoose: () =>
                    setNewChatDefault(newChatDefault === option.provider ? 'ask' : option.provider),
                }}
              >
                <ProviderIcon provider={option.provider} /> {option.name}
              </ChoiceWithStar>
            ))}
          </ToggleGroup>
          </div>
          {/* Which account, between which agent and where to work. An agent
              with nothing to sign in to has no section at all rather than a
              section with one row in it. */}
          {newProviderHasAccounts && (newAccounts.length > 1 || newAccountsUnread) && (
            <div className="flex flex-col gap-2" data-testid="new-chat-profiles">
              <SectionHeading>Account</SectionHeading>
              {newAccountsUnread ? (
                <p className="text-xs text-t-muted">{newAccountsUnread}</p>
              ) : (
                <ToggleGroup
                  type="single"
                  variant="outline"
                  size="md"
                  className="grid grid-cols-2 gap-2"
                  aria-label="Account"
                  value={newAccount}
                  onValueChange={(id) => setNewProfile((was) => ({ ...was, [newProvider]: id }))}
                >
                  {newAccounts.map((profile) => (
                    <ChoiceWithStar
                      key={profile.id}
                      value={profile.id}
                      chosen={newAccount === profile.id}
                      className="justify-start"
                      testid={`new-chat-profile-${profile.id}`}
                      star={{
                        on: (newChatDefaults.profiles[newProvider] ?? 'system') === profile.id,
                        what: accountLabel(profile),
                        testid: `new-chat-profile-default-${profile.id}`,
                        onChoose: () =>
                          setNewChatProfile(
                            newProvider,
                            (newChatDefaults.profiles[newProvider] ?? 'system') === profile.id
                              ? null
                              : profile.id,
                          ),
                      }}
                    >
                      <span className="truncate">{accountLabel(profile)}</span>
                      <SignedOutMark standing={newStanding?.[profile.id]} />
                    </ChoiceWithStar>
                  ))}
                </ToggleGroup>
              )}
            </div>
          )}
          {projectPath && showing === 'new-chat' && (
            <WorkspacePicker
              projectPath={projectPath}
              value={newWhere}
              onChange={setNewWhere}
              onMissing={setWhereMissing}
              disabled={starting !== null}
            />
          )}
          {switchError && <p className="text-xs text-destructive">{switchError}</p>}
          <DialogFooter>
            {moving ? (
              <Button
                variant="primary"
                data-testid="switch-provider-confirm"
                disabled={!newProviderInfo?.available || cannotMoveTo(newProviderInfo, moving.provider) !== null}
                onClick={confirmSwitch}
              >
                Switch
              </Button>
            ) : showing === 'fork' ? (
              <Button
                variant="primary"
                data-testid="fork-confirm"
                disabled={forkPending || !newProviderAvailable}
                onClick={confirmFork}
              >
                {forkPending ? 'Forking…' : 'Fork'}
              </Button>
            ) : (
            <Button
              variant="primary"
              data-testid="new-chat-start"
              // A place that is not yet a place cannot start a chat, and the
              // picker is already saying why underneath it.
              disabled={starting !== null || !newProviderAvailable || whereMissing !== null}
              // The address of any chat but this one.
              onClick={() => confirmMove(chatAddress('new'), () => {
                setShowing(null);
                setRailOpen(false);
                void start(newProvider, newWhere, newProviderHasAccounts ? newAccount : undefined);
              })}
            >
              {starting ? 'Starting…' : 'Start chat'}
            </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  // eslint-disable-next-line react-hooks/exhaustive-deps -- kept as it was
  ), [accounts, badge, confirmFork, confirmSwitch, forkPending, moving, newAccount, newAccounts, newAccountsUnread, newProvider, newStanding, newProviderAvailable, newChatDefault, newChatDefaults.profiles, newWhere, projectId, projectPath, providers, sessionProvider, sessionId, setNewChatDefault, setNewChatProfile, showing, start, starting, switchError, view.profile, whereMissing]);

  const chatList = useMemo(() => (
    <>
      <Sheet contained docked={!phone} open={railOpen} onOpenChange={setRailOpen}>
      <SheetContent
        forceMount
        side="left"
        hideClose
        id={chatListId}
        aria-label={phone ? 'Chats' : undefined}
        aria-describedby={undefined}
        overlayProps={{ 'data-testid': 'chat-rail-scrim', 'data-open': railOpen }}
        data-testid="chat-rail"
        data-open={railOpen}
        style={{ '--chat-left-rail-width': `${leftWidth}px` } as CSSProperties}
        className={cn(
          // On a phone it is a sheet over the transcript, filling everything
          // the bars left over and flush to their underside — no gap, so it is
          // still one surface and not the stray box the manager sent this back
          // for (bw-81wt.30), but it no longer lies on TOP of the bar it was
          // opened from. Covering the bar buried [chat-rail-toggle] under the
          // very sheet it opens (bw-e3dw.9), so it is `absolute` in the work
          // area now rather than `fixed` over the window. On a wide screen it
          // is a column of the row again, and behind the popups as it always
          // was.
          'z-50 h-full shrink-0 bg-background transition-transform md:relative md:z-30 md:translate-x-0',
          // As wide as the list inside it, with no edge of its own, rather than
          // the three-quarter-width bordered sheet the library would draw.
          'absolute inset-y-0 left-0 w-auto max-w-none border-r-0 sm:max-w-none md:overflow-clip',
          railOpen ? 'translate-x-0 shadow-xl' : '-translate-x-full',
          // Folded away manually on a wide screen (bw-flq1.1).
          leftOpen ? 'md:w-[var(--chat-left-rail-width)]' : 'md:invisible md:w-0',
          !resizingLeft && 'md:transition-[width,visibility] md:duration-200 md:ease-out',
        )}
      >
        <ChatSidebar
          projectId={projectId ?? ''}
          projectPath={projectPath ?? ''}
          openSessionId={sessionId}
          everything={everything}
          onOpen={openFromList}
          onSearch={openSearch}
          onToggleEverything={flipEverything}
          // Same reason as `onOpen`: the drawer opened to reach this button, and
          // its job is done once the chat it starts exists — left open, it would
          // sit over the transcript it just created (bw-81wt.5).
          onNewChat={newChat}
          onSwitchProvider={switchProvider}
          onFork={forkFromList}
          startingNewChat={starting !== null}
        />
      </SheetContent>
      </Sheet>
      {leftOpen && (
        <ResizeDivider
          side="left"
          panelId={chatListId}
          value={leftWidth}
          onChange={changeLeftWidth}
          onDragging={setResizingLeft}
          maximum={() => (shellRef.current?.clientWidth ?? window.innerWidth) - (rightOpen && sessionId ? rightWidth : 0) - MIN_CHAT_WIDTH}
        />
      )}
    </>
  ), [changeLeftWidth, chatListId, everything, flipEverything, forkFromList, leftOpen, leftWidth, newChat, openFromList, openSearch, phone, projectId, projectPath, railOpen, resizingLeft, rightOpen, rightWidth, sessionId, starting, switchProvider]);

  const connectorAccount = useMemo(
    () => (sessionProvider ? { provider: sessionProvider, profileId: view.profile ?? SYSTEM_PROFILE } : undefined),
    [sessionProvider, view.profile],
  );
  const chatPlace = useMemo(() => (connectorAccount ? { ...connectorAccount, projectId } : null), [connectorAccount, projectId]);
  const rail = useMemo(() => (
    <>
      {sessionId && (
        <>
          {rightOpen && (
            <ResizeDivider
              side="right"
              panelId={detailsId}
              value={rightWidth}
              onChange={changeRightWidth}
              onDragging={setResizingRight}
              maximum={() => (shellRef.current?.clientWidth ?? window.innerWidth) - (leftOpen ? leftWidth : 0) - MIN_CHAT_WIDTH}
            />
          )}
          <ChatRightRail
            projectId={projectId}
            agents={view.agents}
            finishedAgentCount={view.finishedAgentCount}
            items={railItems}
            sessionId={sessionId}
            state={view.state}
            account={connectorAccount}
            agentControls={view.menu.agentControls}
            onOpenAgent={selectAgent}
            workers={workerLinks.workers}
            orchestrator={workerLinks.orchestrator}
            onOpenChat={open}
            open={rightOpen}
            view={ledgerOpen ? 'ledger' : gitOpen ? 'git' : 'chat'}
            ledgerTopic={ledgerTopic}
            projectPath={projectPath}
            // The Git view follows the chat, not the project: a chat started in
            // a worktree has to show that worktree's branch and its changes,
            // which are not the checkout's (bw-rx1y.1).
            workingIn={facts?.cwd ?? projectPath}
            desktopWidth={rightWidth}
            resizing={resizingRight}
            diffOpen={diffOpen}
            onFlipDiff={showTheDiff}
            onShowFile={showFileInDiff}
            onShowCommit={showCommitInDiff}
            onShowWorkingTree={showWorkingTreeInDiff}
            openCommit={openCommit}
            onToggle={flipRight}
            onPickView={pickView}
            id={detailsId}
          />
        </>
      )}
    </>
  ), [changeRightWidth, detailsId, diffOpen, facts, flipRight, gitOpen, ledgerOpen, ledgerTopic, leftOpen, leftWidth, openCommit, pickView, projectId, projectPath, resizingRight, rightOpen, rightWidth, sessionId, connectorAccount, showCommitInDiff, showFileInDiff, showTheDiff, showWorkingTreeInDiff, view.state, view.agents, view.finishedAgentCount, railItems, view.menu.agentControls, selectAgent, workerLinks, open]);

  // A task can move the current chat into a worktree and start a new
  // session. Let the chips make room as those two updates arrive.
  const folderChip = useSizeTransition<HTMLButtonElement>('width', facts?.folder, { scope: sessionId });
  const branchChip = useSizeTransition<HTMLSpanElement>('width', facts?.branch, { scope: sessionId });
  const guidanceSlot = useSizeTransition<HTMLSpanElement>('width', !!view.menu.sharedLibrary, { scope: sessionId });
  const statusLine = useMemo(() => (
    <>
      <ChipRow
        // One distance between every two chips on this line, read from the one
        // place it is defined. The model/mode group inside it set its own pair
        // half a step closer, so the four chips rendered as two pairs instead of
        // a row (bw-ja9l.10), and the limit chips at the far end set theirs
        // closer still. There is now one distance and it goes both ways: a
        // wrapped row used to be told to sit closer than the row it came off,
        // and at four pixels there is nothing closer left to ask for
        // (bw-r8iy.3).
        className={cn(
          'flex min-h-10 shrink-0 flex-wrap items-center border-b border-border/60 px-4 py-1.5 text-sm',
          CHIP_GAP,
        )}
      >
        {sessionProfileName && <ProfileBadge name={sessionProfileName} provider={sessionProvider} className="hidden group-data-[expanded=true]/chips:inline-flex md:inline-flex" />}
        <MemoryBadge />
        <span ref={guidanceSlot} className="hidden -ml-1 shrink-0 group-data-[expanded=true]/chips:inline-flex md:inline-flex">
          {view.menu.sharedLibrary && <span className="flex pl-1"><ActiveGuidance snapshot={view.menu.sharedLibrary} /></span>}
        </span>
        {/* The folder chip opens the project's worktrees, with their sizes. */}
        {facts?.folder && (
          <WorktreeBadge sessionId={sessionId ?? ''} projectPath={projectPath ?? ''} cwd={facts.cwd ?? ''} onMoved={() => setMovedCount((count) => count + 1)}>
            <Tooltip label={[facts.cwd, facts.branch].filter(Boolean).join(' · ')}>
              <Badge
                asChild
                hue={hueFor(facts.folder)}
                appearance="light"
                size="sm"
                shape="circle"
                // The whole path and the branch in the tooltip: the chip has room
                // for the one word that tells two copies of a project apart.
                // Never squeezed by the line, and never wider than a name: a chip
                // that shrinks under its own text spills it over its neighbour
                // (bw-7ks.22.15).
                className="hidden max-w-40 shrink-0 gap-1 truncate group-data-[expanded=true]/chips:inline-flex md:inline-flex"
              >
                <Button
                  ref={folderChip}
                  variant="ghost"
                  size="none"
                  data-testid="chat-folder-chip"
                  data-folder={facts.folder}
                  data-branch={facts.branch ?? ''}
                  aria-label={`Worktrees (this chat: ${facts.folder})`}
                >
                  {/* A folder that is a checkout says so: the branch is already in
                      this chip's tooltip, and the mark is what says there is one to
                      hover for (bw-ja9l.12). */}
                  {facts.branch ? (
                    <FolderGit2 className="size-3 shrink-0" aria-hidden="true" />
                  ) : (
                    <Folder className="size-3 shrink-0" aria-hidden="true" />
                  )}
                  <span className="min-w-0 truncate">{facts.folder}</span>
                </Button>
              </Badge>
            </Tooltip>
          </WorktreeBadge>
        )}
        {/* The branch beside the worktree, not folded into its tooltip: the
            two together are what says which task this chat is in,
            and a fact that has to be hovered for is a fact nobody reads
            (bw-ov7a.4). */}
        {facts?.branch && (
          <Tooltip label={`On branch ${facts.branch}`}>
            <Badge
              // Grey on purpose: a worktree and the branch in it usually share
              // a name, and two identically coloured pills side by side read
              // as one thing drawn twice. The mark and the colour together say
              // which is the folder and which is the line of work.
              variant="secondary"
              appearance="light"
              size="sm"
              shape="circle"
              ref={branchChip}
              data-testid="chat-branch-chip"
              data-branch={facts.branch}
              className="hidden max-w-40 shrink-0 gap-1 truncate group-data-[expanded=true]/chips:inline-flex md:inline-flex"
            >
              <GitBranch className="size-3 shrink-0" aria-hidden="true" />
              <span className="min-w-0 truncate">{facts.branch}</span>
            </Badge>
          </Tooltip>
        )}
        {facts?.page && (
          <Badge asChild variant="secondary" appearance="light" size="sm" shape="circle" className="max-w-60 gap-1 truncate">
            <Link href={facts.page.href} data-testid="chat-page">
              <AppWindow className="size-3 shrink-0" aria-hidden="true" />
              <span className="min-w-0 truncate">{facts.page.title}</span>
            </Link>
          </Badge>
        )}
        {/* The stage a workflow run has this chat on. Shown on a phone too:
            it says what the chat is doing, which the folder does not. */}
        {workflowStage && (
          <WorkflowStageChip stage={workflowStage} testId="chat-workflow-stage" className="max-w-60 shrink" />
        )}
        {/* Keep the header to the two glanceable controls: the context gauge
            opens the complete token usage (including total task usage), and
            plan usage opens the account usage limit. The total does not need a
            second, read-only copy beside its own way in (bw-fpuk.1). */}
        <div className={cn('ml-auto flex shrink-0 items-center', CHIP_GAP)}>
          {view.context && (
            <ContextChip
              used={view.context.used}
              window={view.context.window}
              expanded={badge?.kind === 'tokens'}
              onOpen={button => toggleBadge('tokens', button)}
            />
          )}
          <PlanChip usage={plan} expanded={badge?.kind === 'usage' ? badge.current.dataset.window : undefined} onOpen={button => toggleBadge('usage', button)} />
        </div>
      </ChipRow>

      <ChatSection key={sessionId} onResize={resizeChecklist}>
        {checklist.length > 0 && (
          <div className="border-b border-border/60 px-4 py-2" aria-live="polite">
            <TodoPanel items={checklist} onOpen={openTask} />
          </div>
        )}
      </ChatSection>
    </>
  // eslint-disable-next-line react-hooks/exhaustive-deps -- kept as it was
  ), [badge, checklist, facts, plan, projectPath, sessionProvider, sessionId, sessionProfileName, view.context, view.menu.sharedLibrary, workflowStage]);

  const queuedList = useMemo(() => (
    <>
        <QueuedMessages
          messages={lines.waiting}
          working={midTurn}
          stopped={view.state === 'stopped' || view.state === 'errored' || view.state === 'dormant' || stoppedAt !== null}
          busyId={queuedBusyId}
          onPush={pushQueuedSteady}
          onEdit={editQueuedSteady}
          onDrop={dropQueuedSteady}
          mentions={mentions}
          onLook={setLooking}
        />
    </>
  ), [dropQueuedSteady, editQueuedSteady, queuedBusyId, mentions, midTurn, pushQueuedSteady, setLooking, lines.waiting, view.state, stoppedAt]);

  const settingsRow = useMemo(() => (
    <>
          <div className="mt-1.5 flex items-center gap-1 [container-name:composer] [container-type:inline-size]">
            <AttachButton camera={camera} gallery={gallery} files={picker} />
            {/* Both act on THIS chat, and are kept in their own settings so the
                next one opens on them too (§8.2.3). */}
            {chatId && <TaskWorkInChip sessionId={chatId} />}
            {/* A page's panel is narrow at any width of the window, so its chat
                always has the settings behind the button. */}
            {!host && <div className="hidden items-center gap-1 composer-wide:flex" data-testid="desktop-composer-settings">
            <Picker
              icon={<ModeMark provider={sessionProvider} mode={view.permissionMode} className="h-3.5 w-3.5" />}
              label="Permission mode"
              testid="mode-picker"
              current={view.permissionMode}
              currentLabel={modeWords(sessionInfo, view.permissionMode)?.label}
              asleep={asleep}
              // The setting's own spelling is not a label: the word is what
              // they have to read to know whether this chat still asks
              // (provider-modes.ts, bw-iiv6).
              options={composer.permissionModes.map((m) => ({
                value: m,
                label: modeWords(sessionInfo, m)?.label ?? m,
              }))}
              defaultValue={permissionDefaults[sessionProvider] ?? null}
              onDefault={keepsDefaults ? (mode) => makeProviderDefault('permission', mode) : undefined}
              onPick={(mode) => steer({ type: 'session.mode', sessionId: chatId, mode })}
            />
            <AutoApprovePicker
              sessionId={chatId}
              on={view.autoApprove}
              asleep={asleep}
              defaultOn={newChatDefaults.autoApprove ?? false}
              onDefault={setAutoApproveDefault}
              onError={setSteerError}
            />
            {sessionAccounts.length > 1 && (
              <Picker
                icon={<UserRound className="h-3.5 w-3.5" />}
                label="Account"
                testid="account-picker"
                current={sessionProfile}
                currentLabel={sessionProfileLabel}
                asleep={asleep}
                options={sessionAccounts.map((profile) => ({
                  value: profile.id,
                  label: accountLabel(profile),
                  hint: profile.system ? 'The account configured on this computer' : undefined,
                  after: <SignedOutMark standing={sessionStanding?.[profile.id]} />,
                  unavailable: busy && profile.id !== sessionProfile
                    ? 'Wait for the current response to finish'
                    : undefined,
                }))}
                onPick={switchAccount}
              />
            )}
            <Picker
              icon={<ModelIcon provider={sessionProvider} model={view.model} identity={selectedModel?.family ?? selectedModel?.publisher} className="h-3.5 w-3.5" />}
              label="Model"
              testid="model-picker"
              // A session that has not been given a model is on the provider's own
              // default, and the list has a row for exactly that.
              current={selectedModel?.value ?? view.model ?? (needsModel ? null : PROVIDER_DEFAULT_MODEL)}
              currentLabel={needsModel ? 'Choose model' : modelWords(view.model ?? PROVIDER_DEFAULT_MODEL, composer.models)}
              asleep={asleep}
              // The list announces ids as often as names, and the chip a few
              // lines above this said something else about the same build. One
              // function names it for both (bw-ja9l.11).
              options={composer.models.map((m) => ({
                value: m.value,
                label: modelName(m.value, m.displayName) ?? m.displayName,
                icon: <ModelIcon provider={sessionProvider} model={m.value} identity={m.family ?? m.publisher} className="h-3.5 w-3.5" />,
                hint: m.description,
                group: m.group,
                unavailable: m.unavailable,
              }))}
              defaultValue={keepsDefaults ? modelDefaults[sessionProvider] ?? null : null}
              onDefault={keepsDefaults ? (model) => makeProviderDefault('model', model) : undefined}
              onPick={(model) => steer({ type: 'session.model', sessionId: chatId, model })}
            />
            <Picker
              icon={<Gauge className="h-3.5 w-3.5" />}
              label="Reasoning effort"
              testid="effort-picker"
              current={view.effort ?? null}
              asleep={asleep}
              options={composer.efforts.map((effort) => ({
                value: effort.value,
                label: effort.displayName,
                hint: effort.description,
              }))}
              defaultValue={effortDefaults[sessionProvider] ?? null}
              onDefault={keepsDefaults ? (effort) => makeProviderDefault('effort', effort) : undefined}
              cannotDefault={(value) => composer.efforts.find((effort) => effort.value === value)?.cannotBeDefault ?? null}
              onPick={(effort) => steer({ type: 'session.effort', sessionId: chatId, effort })}
            />
            {/* The settings changed less often wait behind one button, so the
                row keeps room for the message box. Each still opens its own
                list, over this panel. */}
            <Popover open={moreSettingsOpen} onOpenChange={setMoreSettingsOpen}>
              <PopoverTrigger asChild>
                <Tooltip label={MORE_SETTINGS}>
                  <Button
                    variant="ghost"
                    mode="icon"
                    size="sm"
                    aria-label={MORE_SETTINGS}
                    data-testid="more-composer-settings-button"
                    radius="full" className="text-muted-foreground"
                  >
                    <SlidersHorizontal className="h-4 w-4" />
                  </Button>
                </Tooltip>
              </PopoverTrigger>
              <PopoverContent
                align="start"
                side="top"
                data-testid="more-composer-settings"
                // A setting's tooltip opens on keyboard focus and would take
                // the first Escape, leaving the panel open. Escape on the panel
                // itself closes it; a setting's own list sits outside it and
                // still closes alone.
                onKeyDownCapture={(event) => {
                  if (event.key === 'Escape' && event.currentTarget.contains(event.target as Node)) {
                    event.preventDefault();
                    setMoreSettingsOpen(false);
                  }
                }}
                className="flex w-auto min-w-56 max-w-[min(20rem,calc(100vw-2rem))] flex-col gap-1 p-1.5 [&_[data-testid$='-picker']]:w-full [&_[data-testid$='-picker']]:justify-start"
              >
                <WorkersPicker sessionId={chatId} choice={view.workers} accounts={accounts} providers={providers} asleep={asleep} onError={setSteerError} />
                {composer.collaborationModes.length > 0 && (
                  <Picker
                    icon={<Workflow className="h-3.5 w-3.5" />}
                    label="Collaboration mode"
                    testid="collaboration-mode-picker"
                    current={view.collaborationMode}
                    currentLabel={composer.collaborationModes.find((mode) => mode.value === view.collaborationMode)?.displayName}
                    asleep={asleep}
                    options={composer.collaborationModes.map((mode) => ({
                      value: mode.value,
                      label: mode.displayName,
                      hint: mode.description,
                    }))}
                    onPick={(mode) => steer({ type: 'session.collaboration-mode', sessionId: chatId, mode })}
                  />
                )}
                <SessionConfigPickers
                  options={view.menu.configOptions}
                  sessionId={chatId}
                  asleep={asleep}
                  onError={setSteerError}
                />
              </PopoverContent>
            </Popover>
            </div>}
            <Tooltip label="Chat settings">
              <Button
                variant="ghost"
                mode="icon"
                size="sm"
                aria-label="Chat settings"
                data-testid="mobile-composer-settings"
                radius="full" className={cn('text-muted-foreground', !host && 'composer-wide:hidden')}
                // The settings a chat is being created with are on their way.
                disabled={fresh && pendingSends.length > 0}
                onClick={() => setComposerSettingsOpen(true)}
              >
                <SlidersHorizontal className="h-4 w-4" />
              </Button>
            </Tooltip>
            {view.menu.agentDefinitions.length > 0 && (
              <Tooltip label={view.menu.agentDefinitions.map((agent) => `${agent.name}${agent.description ? ` — ${agent.description}` : ''}`).join('\n')}>
                <Badge
                  variant="secondary"
                  appearance="light"
                  size="sm"
                  data-testid="agent-definitions"
                  /* On this row, so it answers this row: at a 900px window the
                     row is 258px and a chip saying how many agents the chat has
                     is the first thing that has nowhere to go. */
                  className="hidden composer-wide:inline-flex"
                >
                  {view.menu.agentDefinitions.length} agent{view.menu.agentDefinitions.length === 1 ? '' : 's'}
                </Badge>
              </Tooltip>
            )}
            <span className="ml-auto" />
            {/* While it works there are three things a reader can want, and
                all three are on the row rather than behind a shortcut nobody
                was told about: stop what is running, hold what was just
                written, or push it through now. Stop stands alone until there
                is something written — there is nothing to send or hold until
                then — and the rightmost button is always the one Enter
                presses, so the primary action never moves (bw-r54j.4). */}
            {busy ? (
              <Button
                variant="destructive"
                mode="icon"
                size="sm"
                aria-label="Stop"
                data-testid="stop-button"
                radius="full"
                onClick={() => {
                  setSendError(null);
                  motion.expect('stopped', chatId);
                  // A Stop that did not stop anything has to say so. It used to
                  // fail in silence: the rejection went nowhere, the chip went
                  // on spinning, and the only chat this ever happens in is one
                  // already broken enough that Stop is the last thing left to
                  // try (bw-sxzv.4).
                  void sendCommand({ type: 'session.stop', sessionId: chatId }).catch((e: unknown) => {
                    setSendError(`The chat could not be stopped. ${e instanceof Error ? e.message : String(e)}`);
                  });
                }}
              >
                <Square className="h-4 w-4" />
              </Button>
            ) : null}
            <SendButtons
              sessionId={chatId}
              blocked={cannotSend}
              midTurn={midTurn}
              onSend={submitSteady}
              onHold={holdSteady}
            />
          </div>
    </>
  ), [motion, asleep, busy, cannotSend, chatId, fresh, host, pendingSends.length, steer, moreSettingsOpen, composer.collaborationModes, composer.efforts, composer.models, composer.permissionModes, effortDefaults, holdSteady, makeProviderDefault, newChatDefaults.autoApprove, setAutoApproveDefault, midTurn, modelDefaults, permissionDefaults, selectedModel, sessionAccounts, sessionProvider, sessionProfile, sessionProfileLabel, sessionStanding, submitSteady, switchAccount, view.collaborationMode, view.effort, view.menu.agentDefinitions, view.menu.configOptions, view.autoApprove, view.model, view.permissionMode, view.workers, accounts, providers, keepsDefaults, modelName, modelWords, needsModel, sessionInfo]);

  const mobileSettings = useMemo(() => (
    <>
        <Dialog open={composerSettingsOpen} onOpenChange={setComposerSettingsOpen}>
          <DialogContent className="max-w-[calc(100vw-2rem)] sm:max-w-md" data-testid="mobile-composer-settings-dialog">
            <DialogHeader>
              <DialogTitle>Chat settings</DialogTitle>
            </DialogHeader>
            <div className="flex flex-col gap-2 [&_[data-testid$='-picker']]:h-10 [&_[data-testid$='-picker']]:w-full [&_[data-testid$='-picker']]:justify-start [&_[data-testid$='-picker']]:rounded-md">
              <Picker
                icon={<ModeMark provider={sessionProvider} mode={view.permissionMode} className="h-4 w-4" />}
                label="Permission mode"
                testid="mobile-mode-picker"
                current={view.permissionMode}
                currentLabel={modeWords(sessionInfo, view.permissionMode)?.label}
                asleep={asleep}
                options={composer.permissionModes.map((mode) => ({
                  value: mode,
                  label: modeWords(sessionInfo, mode)?.label ?? mode,
                }))}
                defaultValue={permissionDefaults[sessionProvider] ?? null}
                onDefault={keepsDefaults ? (mode) => makeProviderDefault('permission', mode) : undefined}
                onPick={(mode) => steer({ type: 'session.mode', sessionId: chatId, mode })}
              />
              <AutoApprovePicker
                sessionId={chatId}
                on={view.autoApprove}
                asleep={asleep}
                mobile
                keep={fresh ? keepAhead : undefined}
                defaultOn={newChatDefaults.autoApprove ?? false}
                onDefault={setAutoApproveDefault}
                onError={setSteerError}
              />
              <WorkersPicker sessionId={chatId} choice={view.workers} accounts={accounts} providers={providers} asleep={asleep} mobile keep={fresh ? keepAhead : undefined} onError={setSteerError} />
              {composer.collaborationModes.length > 0 && (
                <Picker
                  icon={<Workflow className="h-4 w-4" />}
                  label="Collaboration mode"
                  testid="mobile-collaboration-mode-picker"
                  current={view.collaborationMode}
                  currentLabel={composer.collaborationModes.find((mode) => mode.value === view.collaborationMode)?.displayName}
                  asleep={asleep}
                  options={composer.collaborationModes.map((mode) => ({
                    value: mode.value,
                    label: mode.displayName,
                    hint: mode.description,
                  }))}
                  onPick={(mode) => steer({ type: 'session.collaboration-mode', sessionId: chatId, mode })}
                />
              )}
              {/* On a project's page the chat list changes the agent. */}
              {host && (
                <Picker
                  icon={<ProviderIcon provider={sessionProvider} className="h-4 w-4" />}
                  label="Agent"
                  testid="mobile-agent-picker"
                  current={sessionProvider}
                  asleep={asleep}
                  options={providers.map((option) => ({
                    value: option.provider,
                    label: option.name,
                    icon: <ProviderIcon provider={option.provider} className="h-3.5 w-3.5" />,
                    unavailable: option.provider === sessionProvider ? undefined
                      : !option.available ? whyUnavailable(option)
                      : busy ? 'Wait for the current response to finish'
                      : fresh ? undefined
                      : cannotMoveTo(option, sessionProvider) ?? undefined,
                  }))}
                  onPick={(provider) => {
                    if (provider !== sessionProvider) steer({ type: 'session.profile', sessionId: chatId, provider, profileId: accountOf(provider) });
                  }}
                />
              )}
              {sessionAccounts.length > 1 && (
                <Picker
                  icon={<UserRound className="h-4 w-4" />}
                  label="Account"
                  testid="mobile-account-picker"
                  current={sessionProfile}
                  currentLabel={sessionProfileLabel}
                  asleep={asleep}
                  options={sessionAccounts.map((profile) => ({
                    value: profile.id,
                    label: accountLabel(profile),
                    hint: profile.system ? 'The account configured on this computer' : undefined,
                    after: <SignedOutMark standing={sessionStanding?.[profile.id]} />,
                    unavailable: busy && profile.id !== sessionProfile
                      ? 'Wait for the current response to finish'
                      : undefined,
                  }))}
                  onPick={switchAccount}
                />
              )}
              <Picker
                icon={<ModelIcon provider={sessionProvider} model={view.model} identity={selectedModel?.family ?? selectedModel?.publisher} className="h-4 w-4" />}
                label="Model"
                testid="mobile-model-picker"
                current={selectedModel?.value ?? view.model ?? (needsModel ? null : PROVIDER_DEFAULT_MODEL)}
                currentLabel={needsModel ? 'Choose model' : modelWords(view.model ?? PROVIDER_DEFAULT_MODEL, composer.models)}
                asleep={asleep}
                options={composer.models.map((model) => ({
                  value: model.value,
                  label: modelName(model.value, model.displayName) ?? model.displayName,
                  icon: <ModelIcon provider={sessionProvider} model={model.value} identity={model.family ?? model.publisher} className="h-3.5 w-3.5" />,
                  hint: model.description,
                  group: model.group,
                  unavailable: model.unavailable,
                }))}
                defaultValue={keepsDefaults ? modelDefaults[sessionProvider] ?? null : null}
                onDefault={keepsDefaults ? (model) => makeProviderDefault('model', model) : undefined}
                onPick={(model) => steer({ type: 'session.model', sessionId: chatId, model })}
              />
              <Picker
                icon={<Gauge className="h-4 w-4" />}
                label="Reasoning effort"
                testid="mobile-effort-picker"
                current={view.effort ?? null}
                asleep={asleep}
                options={composer.efforts.map((effort) => ({
                  value: effort.value,
                  label: effort.displayName,
                  hint: effort.description,
                }))}
                defaultValue={effortDefaults[sessionProvider] ?? null}
                onDefault={keepsDefaults ? (effort) => makeProviderDefault('effort', effort) : undefined}
                cannotDefault={(value) => composer.efforts.find((effort) => effort.value === value)?.cannotBeDefault ?? null}
                onPick={(effort) => steer({ type: 'session.effort', sessionId: chatId, effort })}
              />
              {fresh && ahead.pending && (
                <p role="status" className="flex h-10 items-center gap-2 px-2.5 text-xs text-muted-foreground"><Spinner size="xs" />Loading models…</p>
              )}
              {fresh && ahead.reason && <p className="px-2.5 py-2 text-xs text-muted-foreground">{ahead.reason}</p>}
              {fresh && ahead.error && <ReadFailed what="Couldn’t load the models." why={ahead.error} onRetry={ahead.retry} />}
              <SessionConfigPickers
                options={view.menu.configOptions}
                sessionId={chatId}
                asleep={asleep}
                mobile
                onError={setSteerError}
              />
            </div>
          </DialogContent>
        </Dialog>
    </>
  ), [asleep, busy, accountOf, ahead.error, ahead.pending, ahead.reason, ahead.retry, fresh, host, keepAhead, steer, composer.collaborationModes, composer.efforts, composer.models, composer.permissionModes, composerSettingsOpen, effortDefaults, makeProviderDefault, newChatDefaults.autoApprove, setAutoApproveDefault, modelDefaults, permissionDefaults, selectedModel, sessionAccounts, sessionProvider, chatId, sessionProfile, sessionProfileLabel, sessionStanding, switchAccount, view.collaborationMode, view.effort, view.menu.configOptions, view.autoApprove, view.model, view.permissionMode, view.workers, accounts, providers, keepsDefaults, modelName, modelWords, needsModel, sessionInfo]);

  if (!projectId || !projectPath) {
    return <div className="p-8 text-muted-foreground">Select a project</div>;
  }

  /**
   * On a phone the conversation gets the whole screen and the list of chats
   * becomes a drawer over it: a 288px rail beside a 390px screen leaves the
   * transcript unreadable, and the composer is what must stay in reach.
   */
  /**
   * The diff pane, with a header that says what it shows and how to put it
   * away (bw-v79ny.4). One element for both places it stands: beside the
   * conversation on a wide screen, in its place on a phone.
   */
  // The diff follows the chat, not the project: a chat in a worktree shows
  // that worktree's changes (bw-rx1y.1).
  const diffRoot = facts?.cwd ?? projectPath;
  const diffPane = (
    <div
      data-testid="git-diff-pane"
      // Focusable, so a click inside it gives Esc somewhere to land.
      tabIndex={-1}
      className="flex min-h-0 flex-1 flex-col outline-none"
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || event.defaultPrevented) return;
        event.preventDefault();
        closeDiff();
      }}
    >
      <div data-testid="git-diff-header" className="flex h-12 shrink-0 items-center gap-2 border-b border-border/60 pl-3 pr-1 md:h-9">
        {openCommit ? (
          <GitCommitHorizontal className="size-4 shrink-0 text-sky-400" aria-hidden="true" />
        ) : (
          <FileDiff className="size-4 shrink-0 text-sky-400" aria-hidden="true" />
        )}
        <span className="truncate text-sm font-medium">
          {openCommit ? `Commit ${openCommit.slice(0, 7)}` : 'Uncommitted changes'}
        </span>
        {diffRoot && (
          <Tooltip label={diffRoot} side="bottom">
            <span className="truncate text-xs text-muted-foreground">
              {diffRoot.split('/').filter(Boolean).pop()}
            </span>
          </Tooltip>
        )}
        <ToolButton
          icon={<X />}
          label="Close diff"
          className="ml-auto"
          data-testid="git-diff-close"
          onClick={closeDiff}
        />
      </div>
      {/* One diff per worktree, and never the last chat's: the open-and-shut
          state inside is kept by file path, which means nothing in another
          checkout. */}
      <GitDiffView
        key={diffRoot ?? ''}
        path={diffRoot}
        focus={diffFocus}
        commit={openCommit}
        onShowCommit={showCommitInDiff}
        onShowWorkingTree={showWorkingTreeInDiff}
      />
    </div>
  );

  const shell = (inner: React.ReactNode) => (
    <ChatModels.Provider value={composer.models}>
    <ChatMotion.Provider value={motion}>
    <LiveTasksContext.Provider value={liveTasks}>
    <ComposerPrefillContext.Provider value={sessionId ? prefillComposer : null}>
    {/* The height is the shell's to give: this box fills what the bars left. */}
    <div ref={shellRef} className="relative flex min-h-0 flex-1">
      {/* First thing on the row, ahead of Chat/Board/Reports: the way into the
          chat list is not a tool of this tab, it opens a whole other
          pane, the same reason the right rail's own way in sits on the bar and
          not inside either pane (bw-81wt.5). */}
      {!host && barLead}

      {!host && barTools}

      {/* The far right of the bar, mirroring the chat list's button on the far
          left: the two panels of this screen, each reached from its own edge.
          Both toggles are icons a user learns once; a bar of words for six
          controls is the bar that put "New Chat" off the edge of a 390px
          screen (bw-81wt.5, .8). */}
      {!host && barTrail}

      {!host && panels}

      {/* The library's sheet, contained in the work area on a phone, with its own
          dimming beside it; on a wide screen (`docked`) a column of the row.
          Kept drawn while shut, so it slides rather than snaps. */}
      {!host && chatList}
      <div className="flex min-w-0 flex-1 flex-col">{inner}</div>
      {/* The chat's own column. Only when there IS a chat: an empty rail beside
          an empty screen says nothing and takes width to say it. */}
      {!host && rail}
    </div>
    </ComposerPrefillContext.Provider>
    </LiveTasksContext.Provider>
    </ChatMotion.Provider>
    </ChatModels.Provider>
  );

  // A worktree may still be under construction. Only show a composer
  // when it belongs to the new chat.
  if (starting && starting.id !== sessionId) {
    return shell(<div role="status" className="m-auto"><Spinner /> Creating worktree…</div>);
  }

  if (!sessionId) {
    return shell(
      <div className="flex flex-1 flex-col items-center justify-center gap-4">
        <p className="text-muted-foreground">No chat selected</p>
        {/* One button, and the dialog behind it. This screen used to ask the
            dialog's questions over again — which agent, and where to work —
            so every question the dialog grew had to be answered twice
            (bw-5ihw.9). */}
        <Button
          variant="primary"
          onClick={() => newChat()}
          disabled={!availableProvider}
          data-testid="new-chat"
        >
          <Plus data-testid="new-chat-empty-plus" aria-hidden="true" />
          New Chat
        </Button>
        {startError && <Panel asChild tone="danger" className="max-w-lg text-center text-sm text-danger"><p>{startError}</p></Panel>}
      </div>,
    );
  }

  return shell(
    <div className="flex min-h-0 flex-1 flex-col" data-testid="chat-tab" data-session-id={sessionId}>
      {/* The whole conversation takes a dropped file, not just the one line at
          the bottom that CodeMirror answers for. A file dropped on the
          transcript used to leave the app entirely — the browser opened it —
          which is the worst answer available to a gesture aimed at the biggest
          target on the screen (bw-p4r3.1). The box keeps its own aim: a drop it
          took is already prevented by the time it reaches here.

          Wrapped rather than indented: this is one element around six hundred
          lines that have not otherwise moved, and a diff of the whole pane
          would hide the one line that changed. */}
      <div
        ref={measureSplit}
        data-testid="chat-split"
        data-diff={showDiff && !phone ? (stacked ? 'stacked' : 'beside') : undefined}
        className={cn('flex min-h-0 flex-1', stacked ? 'flex-col' : 'flex-row')}
      >
      <FileDropTarget
        className="flex min-h-0 min-w-0 flex-1 flex-col"
        onFiles={(files) => void absorb(files, undefined, 'drop')}
        // Nothing to attach to while another program holds the chat: there is
        // no box on the screen to put a badge in.
        disabled={ownership.kind === 'elsewhere'}
      >
      {/* Nothing on this line grows with the work: the cards, the reports and
          what the chat has spent are all in the column beside it
          (docs/agent-workbench.md §8.2.6). It is drawn as one line wherever
          there is room for one; short of that it wraps rather than clipping,
          because a pill that is merely cut off is a pill nobody can read and
          `overflow-hidden` used to make the wire's own model name push the
          plan chip and its number straight off a 390px screen with no way
          back to them (bw-81wt.5). */}
      {!host && statusLine}

      <SplitPaths.Provider value={splitPaths}>
      {/* What this chat's own worktree has changed, standing where the
          conversation stands (bw-rx1y.4). The status line above it and the box
          below it do not move, so the user can go on talking to the agent
          while reading what it wrote. */}
      {/* On a phone the diff stands where the conversation stands (bw-rx1y.4);
          the status line above it and the box below it do not move. */}
      {diffInPlace && diffPane}
      {/* The conversation and the one way back to it, which floats over its
          bottom corner rather than taking a line of its own.

          Hidden rather than unmounted while the diff stands in for it. The
          transcript is virtualised: unmounting it throws away every row height
          the virtualiser measured along with the user's place in the
          conversation, so coming back from the diff would land them somewhere
          near the end instead of on the line they left — the same fault the
          per-chat `key` on DrawnTranscript was added to stop (bw-t26l.20).
          `display: none` costs nothing to keep, and the one number a hidden box
          may not keep — where the user was — is written down and put back. */}
      <div className={cn('relative flex min-h-0 flex-1 flex-col', diffInPlace && 'hidden')}>
      <RefreshStatus active={!starting && view.catchingUp}>Catching up…</RefreshStatus>
      <div
        ref={paneRef}
        // The browser keeps a pane's place for it by moving the pane when
        // something above changes size, which is a scroll nobody made and which
        // this chat reads as the user taking it over. It holds its own place —
        // at the end while that is what they are watching, and on their own row when
        // older messages arrive above them — so the browser's guess is disabled.
        className="w-full flex-1 overflow-y-auto [overflow-anchor:none]"
        data-testid="transcript"
        data-transcript
        // One listener for every file chip in the conversation, wherever it was
        // drawn: in a message, in a command, or on a tool row's own line. A
        // chip that answers here never lets the click reach what it sits inside
        // (bw-khe.13).
        //
        // On the way DOWN, not up: a tool row's toggle sits below this, and by
        // the time a click had bubbled back to here that button had already run
        // and opened the row. Caught on the way down, stopping the click stops
        // everything under it — the row a chip sits on stays as the user left
        // it, which the browser check proves.
        //
        // The right-click and the long press come with it, so the menu of
        // everywhere a path can go is on every chip in the conversation
        // (bw-g3o3.9).
        {...paths.chips}
      >
        {paths.menu}
        {/* One box around the whole conversation, whose height is what says the
            conversation grew — an image arriving late or a line still being
            typed moves it without a row being added, and the user watching
            the end must stay at the end through both. */}
        <div ref={contentRef} data-testid="transcript-rows" className="mx-auto flex w-full max-w-[110ch] flex-col gap-3 px-4 pb-[calc(1rem+var(--mini-player))] pt-4">
        {starting && (
          <div data-testid="chat-starting" role="status" className="flex items-center justify-center gap-2 py-4 text-sm text-muted-foreground">
            <Spinner /> Starting {providerName(providers, starting.provider)} chat…
          </div>
        )}
        {startError && <p role="alert" className="text-sm text-destructive">{startError}</p>}
        {!starting && loading && (
          <div
            data-testid="chat-loading"
            role="status"
            className="flex min-h-32 items-center justify-center gap-2 text-sm text-muted-foreground"
          >
            <Spinner />
            Loading conversation…
          </div>
        )}
        {/* Only when what is hidden is their own doing: a chat that has said
            nothing yet holds the machine's own start-up lines and nothing else,
            and the quiet start hides those for them (bw-aqpc). */}
        {drawn.length === 0 && !loading && host?.empty}
        {rows.length === 0 && hisDoing(transcript, offKinds) && (
          <NothingShowing hidden={view.items.length} onShowAll={() => changeKinds(EVERYTHING)} />
        )}
        {!loading && paneMounted && (
          <ChatAccount.Provider value={chatAccount}>
          <ChatPlaceContext.Provider value={chatPlace}>
          <MessageRepliesContext.Provider value={replies}>
          <AddImageContext.Provider value={addsImages}>
          <ImageMenuArea>
          <ControlSnapshot.Provider value={controls.snapshot}>
          <DrawnTranscript
            key={sessionId}
            snapshot={view.snapshotSeq}
            used={controls.used}
            rows={drawn}
            loadedItems={view.items.length}
            primaryItems={view.items.filter((item) => !fromSubagent(item)).length}
            sessionId={sessionId}
            mentions={mentions}
            onLook={setLooking}
            pane={pane}
            atBottom={atTheEnd}
            onOlder={view.loadOlder}
            target={target}
            onArrived={arrived}
            toTheEnd={toTheEnd}
            stand={stand}
            onAdjusted={onAdjusted}
            syncPane={syncPane}
          />
          </ControlSnapshot.Provider>
          </ImageMenuArea>
          </AddImageContext.Provider>
          </MessageRepliesContext.Provider>
          </ChatPlaceContext.Provider>
          </ChatAccount.Provider>
        )}
        {signing.dialog}
        {view.error && <Panel tone="danger" className="text-sm text-danger">{view.error}</Panel>}
        {/* What it is doing, where they are looking. Present exactly while it owes
            an answer (docs/agent-workbench.md §8.2.2) — whoever owes it, which
            is the whole of what `workingLine` decides. Not while the chat is
            still loading: the page has not heard from it yet, and a chat it
            has not heard from reads as the blank one, whose word is
            "Starting" — a second spinner under the loading line (bw-721t.1). */}
        {fresh && pendingSends.length > 0 && <Spinner size="xs" label="Starting…" />}
        <div ref={statusHeight} className="-mt-3 shrink-0 overflow-clip">
          {showWorking && <div className="pt-3"><OurWorkingLine {...atWork} counting={busy ? reading : null} /></div>}
        </div>
        </div>
      </div>
      {/* The way back floats over the conversation's own bottom corner, the way
          every chat draws it. It was given a strip of its own for a while, to
          keep it off the last line of text (bw-n6yh.9); a whole row of empty
          screen between the conversation and the box you type in costs more
          than the corner of one line it sits over, and the manager asked for it
          floating (bw-n6yh.13). The frame is the width of the conversation
          rather than the window, so the button sits at the text's own right
          edge on a wide screen, and passes clicks through everywhere else. */}
      <div className="pointer-events-none absolute inset-y-0 left-1/2 w-full max-w-[110ch] -translate-x-1/2">
        <BackToNow missed={missed} shown={!atTheEnd} onClick={() => toTheEnd(motionAllowed() ? 'smooth' : 'auto')} />
      </div>
      </div>
      </SplitPaths.Provider>

      <div ref={edge} className="border-t border-border/60 px-4 py-3">
        {/* Nothing to write in while another program holds the conversation.
            The box used to be drawn in full and refuse every keystroke, which
            is a door with a lock on it where there is no door: typing here
            would wake a SECOND agent on the same record (§6.3.3), so what
            stands in its place is the one line that says who is in there. It
            comes back by itself when they close the chat, because the stream this is
            read from does (bw-96is). The line's words are the reading's, so it
            cannot contradict the mark at the top of the pane (bw-96is.9). */}
        {/* What is waiting, above the box it was written in and below the
            answer it is waiting on. Drawn even while another program holds the
            chat: those messages are still the user's, and dropping one is
            something they can still do. */}
        {/* Whatever in this chat needs the user, pinned by its importance
            above everything else here (waiting-bar.tsx). */}
        <WaitingBar key={sessionId} items={waitingHere} tasks={liveTasks} ready={waitingLoaded && !waitingError} />
        {queuedList}
        {/* Nothing can run in a folder that has been removed: the way to bring it back
            stands where the box was, as it does in the Git tab. */}
        {facts?.folderMissing && sessionId ? (
          <WorktreeMissing sessionId={sessionId} cwd={facts.cwd} className="mx-auto w-full max-w-[110ch]" />
        ) : ownership.kind === 'elsewhere' ? (
          <p data-testid="open-elsewhere" className="mx-auto w-full max-w-[110ch] px-4 py-3 text-xs text-info">
            {externalSessionLine(state)}
          </p>
        ) : (
        <ComposerFrame testId="composer-frame">
          {stoppedAt !== null && <UsageStoppedBanner level={stoppedAt} />}
          <ComposerBody
            sessionId={chatId}
            where={where}
            disk={disk}
            attached={attached}
            setAttached={setAttached}
            steerError={steerError}
            sendError={sendError}
            picker={picker}
            gallery={gallery}
            camera={camera}
            typing={typing}
            absorb={absorbSteady}
            completeFiles={completeFiles}
            describe={describe}
            onKey={composerKeySteady}
          />
          {/* The row asks its OWN width, not the window's, and that is what
              `[container-type:inline-size]` is here for. Above `md` the chat's
              two rails stop being sheets and become 288px columns, so this row
              is given what is left of the window rather than the window: 258px
              at a 900px window and 458px at an 1100px one, against a row of
              pickers that needs 656. No media query can see that — a
              `min-width` reads the window — so the row wore the desktop
              pickers and printed them over each other from 768 all the way to
              about 1250 (bw-e3dw.12).

              Naming the container `composer` makes the row the thing its own
              children measure themselves against, which is the question in one
              step: `composer-wide:` below is "is this row wide enough to hold
              its pickers", defined once in `tailwind.config.ts`. It agrees with
              `md:` at every width where the rails are sheets and this row is
              the window, which is everywhere bw-e3dw.11 measured; it differs
              only where the rails are columns. */}
          {starting ? (
            <div className="flex justify-end">
              <SendButtons sessionId={chatId} blocked={cannotSend || pendingSends.length > 0} midTurn={false} onSend={submitSteady} onHold={holdSteady} />
            </div>
          ) : settingsRow}
        </ComposerFrame>
        )}
        {mobileSettings}
      </div>

      </FileDropTarget>
      {/* What this chat's checkout has changed, beside the conversation rather
          than over it, so both are read at once and either can be pointed at
          (bw-v79ny.4). Above the conversation instead when the two would not
          both fit across. */}
      {showDiff && !phone && (
        <>
          {!stacked && (
            <ResizeDivider
              side="right"
              value={diffBeside}
              onChange={changeDiffWidth}
              largest={MAX_DIFF_WIDTH}
              label="Resize diff"
              testId="git-diff-resizer"
              maximum={() => splitWidth - MIN_CHAT_WIDTH}
            />
          )}
          <div
            className={cn('flex min-h-0 min-w-0 flex-col', stacked ? 'order-first h-1/2 border-b border-border/60' : 'shrink-0')}
            style={stacked ? undefined : { width: diffBeside }}
          >
            {diffPane}
          </div>
        </>
      )}
      </div>

      <AddImageContext.Provider value={addsImages}>
      {looking && <AttachmentViewer image={looking.image} set={looking.set} onClose={() => setLookingAt(null)} />}
      {/* Read from the row as it stands right now, never from what was clicked:
          an agent opened while it works goes on working, and its clock, its
          spend and its answer keep arriving behind the pane. */}
      {agentOpen && (
        <AgentView
          row={agentOpen}
          items={view.items}
          sessionId={sessionId}
          controls={view.menu.agentControls}
          provider={sessionProvider}
          mentions={mentions}
          onClose={() => setOpenAgent(null)}
        />
      )}
      </AddImageContext.Provider>
    </div>,
  );
}
