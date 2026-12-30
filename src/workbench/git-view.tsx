/**
 * What the project has changed, beside the conversation that changed it
 * (bw-8dp8).
 *
 * Atelier's agents write into a project's checkout all day, and until now the
 * only way to see what one of them did — or to save it — was to leave the app
 * for a terminal. This is the second of the right rail's two views, not a
 * panel of its own: the rail already sits beside this chat, already folds to
 * nothing when it is shut and already becomes a sheet on a phone, and a second
 * column beside it would leave a 390px screen with no conversation on it.
 *
 * Files are picked whole. Hunk-level staging is out of scope for this job and
 * deliberately so — it is not a smaller version of this panel but a different
 * one, with a diff view, a gutter and its own write path (the epic's notes on
 * how VS Code and GitButler do it, if it is ever wanted).
 *
 * What git says when it refuses is shown as git said it. The server hands back
 * stderr untruncated (bw-8dp8.3) and this puts it on the screen: a rejected
 * push, a commit with nothing picked and a merge conflict all explain
 * themselves perfectly well in git's own words, and rewording them into "could
 * not commit" is how a panel becomes a thing to be got around.
 */
'use client';

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import { useVirtualizer } from '@tanstack/react-virtual';
import {
  Archive,
  ArchiveRestore,
  ChevronRight,
  CloudDownload,
  Download,
  FileDiff,
  FolderGit2,
  GitBranch as BranchIcon,
  Minus,
  MoreHorizontal,
  Play,
  Plus,
  RefreshCw,
  Sparkles,
  Trash2,
  Undo2,
  Upload,
  X,
} from 'lucide-react';

import { ToolButton } from '@/components/shell';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button, buttonVariants } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { Picker } from '@/components/ui/picker';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip } from '@/components/ui/tooltip';
import { ApiError, git, type GitBranch, type GitChange, type GitCommit, type GitStatus } from '@/lib/api';
import { animateAction, motionAllowed } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { CommitLog } from '@/workbench/commit-log';
import {
  howManyFiles,
  quietlyOn,
  reportOn,
  type DeedReport,
  type GitDeed,
} from '@/workbench/git-deeds';
import { usePathActions } from '@/workbench/path-menu';
import { readRepositoryStatus } from '@/workbench/repository-status';
import { SplitColumn } from '@/workbench/split-column';
import { useRepositoryReads } from '@/workbench/use-repository-reads';
import { FOLDER_FIXED, WorktreeMissing } from '@/workbench/worktree-missing';

/**
 * A repository-relative path made absolute. git talks in paths relative to the
 * checkout; everything that OPENS a path in this app talks in absolute ones.
 */
export function under(root: string, file: string): string {
  return `${root.replace(/\/+$/, '')}/${file}`;
}

/**
 * What went wrong, in git's own words.
 *
 * The server answers a failed call with git's stderr whole, and the fetch
 * wrapper puts its own `API error: 500` in front of it. The number is the app's
 * business and not the user's, so it comes off and git's sentence leads.
 */
export function gitSaid(trouble: unknown): string {
  const said = trouble instanceof Error ? trouble.message : String(trouble);
  return said.replace(/^API error: \d+ /, '');
}

/**
 * Whether the call failed for want of a key nobody has unlocked.
 *
 * The server marks the one refusal an SSH passphrase could clear, and says so
 * in the answer rather than in the sentence — ssh gives the same words whether
 * a key is locked, missing or simply not accepted, so no amount of reading its
 * text would tell them apart. Anything else is left alone: a rejected push and
 * an HTTPS password are not a locked key, and offering to unlock one would
 * send the user hunting for a passphrase that was never the trouble.
 */
function wantsAKey(trouble: unknown): boolean {
  return (
    trouble instanceof ApiError
    && (trouble.body as { needsPassphrase?: boolean } | undefined)?.needsPassphrase === true
  );
}

/** Whether the read failed because the folder itself has been removed. */
export function folderMissing(trouble: unknown): boolean {
  return (
    trouble instanceof ApiError
    && (trouble.body as { folderMissing?: boolean } | undefined)?.folderMissing === true
  );
}

/** Whether the read failed because the folder has no repository at all. */
export function notARepository(trouble: unknown): boolean {
  return (
    trouble instanceof ApiError
    && (trouble.body as { notARepository?: boolean } | undefined)?.notARepository === true
  );
}

/**
 * What a call is to be reported as: which operation it is, the short line that
 * goes under the label, and — where git's own answer says it better than the
 * panel could guess — how to read that line off what came back.
 *
 * `quiet` is for an operation whose result is already on the screen; see
 * `quietlyOn`. It still reports a failure.
 */
interface Telling {
  deed: GitDeed;
  note?: string;
  quiet?: boolean;
  ended?: (answer: unknown) => string | undefined;
}

/** A commit subject cut to the length a toast has room for. */
function shortened(subject: string): string {
  const one = subject.split('\n')[0].trim();
  return one.length > 60 ? `${one.slice(0, 59)}…` : one;
}

/**
 * One band of the view. The same shape as the rail's own sections, kept here
 * rather than shared: importing it from the rail would have the rail and its
 * view importing each other, for four lines of class names.
 */
function Section({
  title,
  count,
  testId,
  actions,
  collapsed,
  onToggle,
  children,
}: {
  title: string;
  count?: number;
  testId?: string;
  /** Whether the group is folded to its heading. */
  collapsed?: boolean;
  /** Folding and unfolding it. Without this the heading is only a heading. */
  onToggle?: () => void;
  /** What can be done to the whole group, drawn on the heading's own line. */
  actions?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <div
      className="flex flex-col gap-1.5 px-3 py-2"
      data-testid={testId}
      data-count={count}
      data-collapsed={collapsed || undefined}
    >
      {/* The heading and the group's own buttons share one line: a rail this
          narrow has no room for a second, and a bulk action belongs against
          the group it acts on rather than in a menu somewhere above it. */}
      <div className="flex items-center gap-1">
        <h3 className="min-w-0 flex-1 truncate text-[11px] font-medium uppercase tracking-wide text-muted-foreground">
          {onToggle ? (
            <Button
              type="button"
              size="xs"
              variant="ghost"
              className="-ml-1 h-5 w-full min-w-0 justify-start gap-1 px-1 text-[11px] font-medium uppercase tracking-wide text-muted-foreground"
              aria-expanded={!collapsed}
              data-testid="git-section-toggle"
              onClick={onToggle}
            >
              <ChevronRight
                className={cn('size-3 shrink-0 transition-transform motion-reduce:transition-none', !collapsed && 'rotate-90')}
                aria-hidden="true"
              />
              <span className="truncate">{title}</span>
              {count === undefined ? null : <span className="tabular-nums text-t-faint">{count}</span>}
            </Button>
          ) : (
            <>
              {title}
              {count === undefined ? null : <span className="ml-1 tabular-nums text-t-faint">{count}</span>}
            </>
          )}
        </h3>
        {!collapsed && actions}
      </div>
      {!collapsed && children}
    </div>
  );
}

/**
 * Every state a file can be in on a row: its letter, its colour, and the word
 * the letter stands for.
 *
 * The letter used to be the whole of it, and every letter was drawn in the one
 * grey the section headings were drawn in — RGB(161,161,170), measured off the
 * screen — so an added file, a changed one and a new one looked the same
 * and telling them apart meant reading the heading above the row instead of
 * glancing at the row (bw-8dp8.10). Every other git client colours these.
 *
 * The colours are the theme's own semantic names, never a colour spelled here.
 * `success`, `warning`, `info` and `destructive` resolve through
 * `--color-*-accent` in globals.css to `--success` / `--warning` / `--info` /
 * `--danger`, which all eleven palettes set for themselves — the light ones
 * around 30-54% lightness, the dark ones 45-83%. So the hue follows whichever
 * theme is live and this file never learns which one that is, which is the
 * whole point of bw-lwp.
 *
 * Measured across all eleven palettes: the three states stay at least 56
 * degrees of hue apart in every one of them, so no theme collapses two of them
 * together. What the tokens do NOT buy is contrast on the four light palettes.
 * The letter against its own 18% tint runs 4.4-5.1:1 on the seven dark
 * palettes but only 1.8-2.8:1 on soft-light, notion-warm, github-clean and
 * catppuccin-latte. That limit is those palettes' own accents and not this
 * row's doing: soft-light's `--warning` cannot clear 2:1 against soft-light's
 * own page at ANY opacity, so a solid or a ghost chip does not rescue it
 * either. Every `appearance="light"` chip in the app sits under the same
 * limit, the `detached` badge further down this file included. Lifting it
 * means changing the light palettes in themes.css, which is a card of its own.
 *
 * Colour is therefore never the only signal, and could not be. The letter
 * stays, the section heading above it stays, and the state's word is on the
 * chip for a pointer — a reader who cannot tell green from amber loses
 * nothing.
 */
/** The groups that can be folded to their headings. */
type Fold = 'conflicted' | 'staged' | 'unstaged' | 'untracked' | 'history';

const FOLDS_KEY = 'workbench.git-folds';

function rememberedFolds(): Fold[] {
  if (typeof window === 'undefined') return [];
  try {
    const kept: unknown = JSON.parse(window.localStorage.getItem(FOLDS_KEY) ?? '[]');
    return Array.isArray(kept) ? (kept as Fold[]) : [];
  } catch {
    return [];
  }
}

/** Which groups are folded, remembered across reloads and projects. */
function useFolds(): { folded: (fold: Fold) => boolean; flip: (fold: Fold) => void } {
  const [folds, setFolds] = useState<Fold[]>([]);
  // Read after mount, so the first paint matches what the server drew.
  useEffect(() => setFolds(rememberedFolds()), []);
  const flip = useCallback((fold: Fold) => {
    setFolds((was) => {
      const next = was.includes(fold) ? was.filter((one) => one !== fold) : [...was, fold];
      try {
        window.localStorage.setItem(FOLDS_KEY, JSON.stringify(next));
      } catch {
        // Nothing to do: the group still folded.
      }
      return next;
    });
  }, []);
  return { folded: (fold) => folds.includes(fold), flip };
}

export type FileState = GitChange['status'] | 'untracked' | 'conflicted';

export const STATUS_LOOK: Record<
  FileState,
  { word: string; tone: 'success' | 'warning' | 'info' | 'destructive'; said: string }
> = {
  added: { word: 'A', tone: 'success', said: 'Added' },
  modified: { word: 'M', tone: 'warning', said: 'Modified' },
  // A mode or a symlink change is modification's rarer cousin, and reads as one.
  typechange: { word: 'T', tone: 'warning', said: 'Type changed' },
  renamed: { word: 'R', tone: 'info', said: 'Renamed' },
  untracked: { word: '?', tone: 'info', said: 'Untracked' },
  deleted: { word: 'D', tone: 'destructive', said: 'Deleted' },
  conflicted: { word: 'U', tone: 'destructive', said: 'Conflicted' },
};

/**
 * One changed file: what it is called, what happened to it, and the one button
 * that moves it between the two groups.
 *
 * The name is drawn first and the folder after it, dimmer, because a rail this
 * narrow truncates from the right and the name is the half that tells two files
 * apart — twelve rows all reading `src/workbench/chat-…` name nothing. The
 * folder is what gives way when there is no room, which is the way round a
 * reader wants it. The whole path is on the row for anything reading it.
 */
function FileLine({
  path,
  absolute,
  state,
  from,
  action,
  label,
  busy,
  onAct,
  extra,
  showsDiff = false,
}: {
  path: string;
  /** Where the file is on disk, so the row opens like every other path. */
  absolute: string;
  state: FileState;
  from?: string | null;
  action: 'stage' | 'unstage';
  label: string;
  busy: boolean;
  onAct: () => void;
  /**
   * The row's other button, when it has one — Discard beside Stage, or Remove
   * beside it on a file git has never heard of. Built where the row is used,
   * because what it does is the view's business and not the row's.
   */
  extra?: React.ReactNode;
  /**
   * Whether a plain click on the name opens this file's section of the diff
   * rather than the file itself (bw-pstm.1). Alt-click and the right-click menu
   * still reach the file, so nothing the name used to do is lost.
   */
  showsDiff?: boolean;
}) {
  const { word, tone, said } = STATUS_LOOK[state];
  const cut = path.lastIndexOf('/');
  const name = cut === -1 ? path : path.slice(cut + 1);
  const folder = cut === -1 ? '' : path.slice(0, cut);
  return (
    <div
      className="flex items-center gap-1.5 rounded-sm py-0.5 pl-1 hover:bg-surface-overlay"
      data-testid="git-file"
      data-action={action}
      data-path={path}
      data-status={word}
    >
      {/* The chip, not a span dressed up as one: the app has one set of parts
          and `src/components/ui/` is where a pill is allowed to be spelled out
          (src/lib/__tests__/one-set-of-parts.test.ts). `light` paints the
          letter in the state's accent on that accent at 18%, so the tint is a
          second signal beside the letter and both come from the live theme. */}
      <Tooltip label={said}>
        <Badge
          size="xs"
          variant={tone}
          appearance="light"
          aria-hidden="true"
          className="shrink-0 font-mono"
        >
          {word}
        </Badge>
      </Tooltip>
      {/* The name carries the marks every other file name in this app carries,
          and no handler of its own: the rail's own listeners answer them — the
          Files tab on a click, the editor on Alt-click, the menu on a
          right-click (bw-g3o3.9). It keeps the row's own type and weight rather
          than becoming a capsule, because a rail of twelve capsules is a rail
          nobody can read down. */}
      <Tooltip label={from ? `${from} → ${path}` : path}>
        {/* A button, so the keyboard reaches it too: Enter is a click, and the
            rail's listener answers it the same. It is one line of a list, so on
            a phone it takes the row's band rather than growing. */}
        <Button
          type="button"
          mode="link"
          variant="inverse"
          underline="solid"
          size="inherit"
          className="flex min-w-0 flex-1 items-baseline gap-1"
          data-reach="row"
          data-testid="git-file-name"
          data-git-show={showsDiff ? path : undefined}
          data-path-mention={absolute}
          data-path-look="link"
        >
          <span data-file-name className="pointer-events-none min-w-0 truncate text-xs text-t-secondary">{name}</span>
          {folder && (
            // Gives way first: a folder truncated still says roughly where the
            // file lives, a name truncated says nothing at all.
            <span className="min-w-0 shrink-[10] truncate text-[10px] text-t-faint">{folder}</span>
          )}
        </Button>
      </Tooltip>
      {extra}
      <Button
        size="xs"
        mode="icon"
        variant="ghost"
        disabled={busy}
        aria-label={`${label} ${path}`}
        data-testid={`git-${action}-file`}
        onClick={onAct}
      >
        {action === 'stage' ? <Plus aria-hidden="true" /> : <Minus aria-hidden="true" />}
      </Button>
    </div>
  );
}

/**
 * One file row's height, and how much of a long list is drawn at a time.
 *
 * A guess, not a rule: the rows are measured as they are drawn. A row is a
 * chip, a name and a `size="xs" mode="icon"` button at `py-0.5`, and that
 * button is 28px, so a row comes out around 32 — but the number that decides
 * where rows sit has to be the height the browser actually gives them, or a
 * list of thousands is laid out against an arithmetic that a change of padding
 * anywhere in the row quietly breaks. The guess only decides how far the
 * scrollbar thinks it can go before anything has been measured.
 *
 * This is not the file tree's 22 next door, and cannot be: a tree row is an
 * icon and a `text-[13px]` name, with no button in it.
 */
const FILE_ROW_HEIGHT = 32;

/** Rows just outside the box, mounted before they are scrolled to. */
const FILE_OVERSCAN = 12;

/**
 * The length at which a list stops drawing itself whole.
 *
 * Under this a section is drawn exactly as it always was, in the rail's own
 * scroll, because that is what an ordinary checkout is and a nested scrollbar
 * around nine files is a worse panel than nine files. Over it the section
 * becomes a box of its own with a screenful in it.
 *
 * The number this exists for is not nine. A checkout whose `.gitignore` does
 * not name its virtualenv, its caches and its build output has thousands of
 * untracked paths — 5,099 measured on one — and `--untracked-files=all` lists
 * every one of them. Drawing a row each left 81,661 nodes in the document and
 * took 6,245 ms against 141 nodes and 68 ms for a checkout with four, and it
 * happened with the rail SHUT, in the Files tab and the Chat tab alike, every
 * five seconds for as long as either was open (bw-o5i3).
 */
const MANY_FILES = 50;

/** How tall a list that windows itself is: twelve rows, then it scrolls. */
const MOST_ROWS_DRAWN = 12;

/**
 * A section's file rows: drawn whole while there are few, a screenful at a
 * time once there are many.
 *
 * Both shapes draw the same rows from the same `row` function, so crossing the
 * threshold changes how much of a list is in the document and nothing else
 * about it — the same row, the same buttons, in the same order.
 */
function FileRows<T>({
  files,
  keyOf,
  row,
  testId,
}: {
  files: T[];
  keyOf: (file: T) => string;
  row: (file: T) => React.ReactNode;
  testId?: string;
}) {
  const pane = useRef<HTMLDivElement>(null);
  const many = files.length > MANY_FILES;
  // Counted zero while the list is short: the hook cannot be called
  // conditionally, and a virtualiser over nothing measures nothing.
  const virtual = useVirtualizer({
    count: many ? files.length : 0,
    getScrollElement: () => pane.current,
    estimateSize: () => FILE_ROW_HEIGHT,
    getItemKey: (index) => keyOf(files[index]!),
    overscan: FILE_OVERSCAN,
  });

  if (!many) {
    return (
      <div className="flex flex-col" data-testid={testId} data-drawn="all">
        {files.map((file) => (
          <div key={keyOf(file)}>{row(file)}</div>
        ))}
      </div>
    );
  }

  return (
    <div
      ref={pane}
      className="overflow-y-auto"
      style={{ maxHeight: `${MOST_ROWS_DRAWN * FILE_ROW_HEIGHT}px` }}
      data-testid={testId}
      data-drawn="window"
    >
      <div className="relative w-full" style={{ height: `${virtual.getTotalSize()}px` }}>
        {virtual.getVirtualItems().map((item) => (
          // No height of its own: `measureElement` reads the height the row
          // came out at and the virtualiser lays the rest out against that, so
          // a row a little taller than the guess pushes its neighbour down
          // instead of being drawn over by it. The diff table beside this does
          // the same with its rows.
          <div
            key={item.key}
            data-index={item.index}
            ref={virtual.measureElement}
            className="absolute left-0 top-0 w-full"
            style={{ transform: `translateY(${item.start}px)` }}
          >
            {row(files[item.index]!)}
          </div>
        ))}
      </div>
    </div>
  );
}

export interface GitViewProps {
  /** The project's working directory. Null while no project is open. */
  path: string | null;
  /**
   * Whether the chat around this panel is showing the diff instead of the
   * transcript (bw-rx1y.4). The panel does not draw the diff — that stands in
   * the conversation's own place, which is wider than this column will ever be
   * — but the button that asks for it belongs here, on the line that already
   * says which checkout is being read. Without `onFlipDiff` there is no button,
   * so a rail drawn outside a chat is unchanged.
   */
  diffOpen?: boolean;
  onFlipDiff?: () => void;
  /**
   * Opening the diff on one file (bw-pstm.1). Given, a plain click on a file's
   * name asks for that file's section of the diff; not given, the name opens
   * the file like every other path in the app.
   */
  onShowFile?: (file: string) => void;
  /**
   * Opening the diff on one commit (bw-g6zy.5). Given, a commit in the lower
   * pane can be pressed and the diff pane draws that commit instead of the
   * working tree; not given, the history is still searched and read but a row
   * does nothing.
   */
  onShowCommit?: (sha: string) => void;
  /** Going back to the working tree, which is what Escape in the list means. */
  onShowWorkingTree?: () => void;
  /** Which commit the diff pane is showing, so the list can mark it. */
  openCommit?: string | null;
  /**
   * Whether the column this panel is in is open.
   *
   * The rail keeps its body mounted whether or not it is showing, so that the
   * fold has something to fade — a panel that unmounts on the way out leaves
   * the shut to happen as a jump. That is right for the fold and wrong for
   * everything else: a shut rail was still asking git for the status of the
   * whole working tree every five seconds and still drawing a row for every
   * path it named. On a checkout with 5,099 untracked paths that was 81,661
   * nodes in a column nobody could see (bw-o5i3).
   *
   * So the panel is told. Shut, it asks nothing and draws no file rows; its
   * own state — a half-written commit message above all — is untouched, which
   * is why this is a flag and not an unmount.
   */
  shown?: boolean;
  /**
   * The chat this panel reads for. Given, a folder that has been removed (the chat's
   * worktree was deleted) offers to make it again or move the chat.
   */
  sessionId?: string;
}

/**
 * What each side of a conflict is called on screen. Git's own words for them,
 * "ours" and "theirs", are not shown: editors call them current and incoming.
 */
const SIDES = { ours: 'current', theirs: 'incoming' } as const;

export function GitView({
  path,
  diffOpen = false,
  onFlipDiff,
  onShowFile,
  onShowCommit,
  onShowWorkingTree,
  openCommit,
  shown = true,
  sessionId = '',
}: GitViewProps) {
  // The rail's file names are file chips, answered by the one set of handlers
  // every other file chip in the app is answered by (bw-g3o3.9).
  const paths = usePathActions();
  const { folded, flip } = useFolds();
  const [status, setStatus] = useState<GitStatus | null>(null);
  const changes = useRef<HTMLDivElement>(null);
  const committed = useRef<HTMLSpanElement>(null);
  const movedFile = useRef<{ root: string; file: string; action: 'stage' | 'unstage'; top: number } | null>(null);
  const fileRow = (action: string, file: string) =>
    Array.from(changes.current?.querySelectorAll<HTMLElement>(`[data-action="${action}"][data-path]`) ?? [])
      .find(row => row.dataset.path === file);
  useLayoutEffect(() => {
    const move = movedFile.current;
    movedFile.current = null;
    if (!move || move.root !== path || !motionAllowed()) return;
    const target = fileRow(move.action === 'stage' ? 'unstage' : 'stage', move.file);
    if (!target) return;
    const distance = Math.min(100, Math.max(-100, move.top - target.getBoundingClientRect().top));
    animateAction(target.querySelector('[data-file-name]'), move.action, [
      { translate: `0 ${distance}px`, opacity: .2, scale: '.92' },
      { translate: '0 0', opacity: 1, scale: '1' },
    ], 360);
  }, [status, path]);
  /**
   * The last saved change, and nothing before it. The history itself belongs
   * to the pane below, which reads it under whatever search is in its box; all
   * this view still needs is the subject to offer when an amend is ticked with
   * nothing written yet.
   */
  const [lastCommit, setLastCommit] = useState<GitCommit | null>(null);
  /** The lines of work this checkout could move to. */
  const [branches, setBranches] = useState<GitBranch[]>([]);
  /**
   * Whether the folder has no repository. The panel then draws one empty state
   * with the way to make one, and none of the controls that need a repository.
   */
  const [noRepository, setNoRepository] = useState(false);
  /** Whether the folder itself has been removed, as a deleted worktree is. */
  const [gone, setGone] = useState(false);
  const [reading, setReading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [fault, setFault] = useState<string | null>(null);
  const [message, setMessage] = useState('');
  /**
   * Whether Commit rewrites the last saved change rather than adding one.
   * Sticky only until it is used: `save` disables it again, so an amend is
   * never the thing that quietly happens to the next commit as well.
   */
  const [amend, setAmend] = useState(false);
  /**
   * The destructive thing that has been asked for and not yet agreed to.
   *
   * There is no browser confirm box anywhere in here. The browser's box is
   * drawn outside the app, cannot be styled, cannot be reached by the
   * end-to-end run without special handling, and — the reason that matters —
   * blocks the whole page while it is up. This is the library's confirmation
   * window, and it names the thing it is about to discard.
   *
   * `run` is stored as a function returning a function, because a plain one
   * passed to `setAsking` would be treated as an updater and called at once,
   * before the user has confirmed it.
   */
  const [asking, setAsking] = useState<{
    said: string;
    verb: string;
    told: Telling;
    run: () => Promise<unknown>;
  } | null>(null);
  /**
   * The one thing the panel has to be told in words before it can act: where a
   * remote lives, or what a new branch is called. One dialog for all of them,
   * so each asks the same way.
   */
  const [naming, setNaming] = useState<{
    title: string;
    label: string;
    placeholder?: string;
    verb: string;
    told: (typed: string) => Telling;
    run: (typed: string) => Promise<unknown>;
  } | null>(null);
  const [named, setNamed] = useState('');
  /**
   * The call that came back wanting an unlocked key, kept so that answering
   * the prompt runs the very thing the user asked for rather than a guess at
   * it — a push that was setting an upstream is still setting one on the
   * second go. How it is to be reported travels with it, so the retry raises
   * the same toast the first go would have.
   */
  const [locked, setLocked] = useState<
    { told: Telling; run: (passphrase?: string) => Promise<unknown> } | null
  >(null);
  /**
   * The passphrase the user typed. Stored only for the duration of the call:
   * every path out of `act` clears it, whether the key was unlocked or not.
   */
  const [passphrase, setPassphrase] = useState('');
  /**
   * Whether a passphrase was already tried and did not open the key. Kept
   * apart from `fault` because it is not a failure of the action — the user
   * is still in the middle of doing it — so it is said quietly inside the
   * prompt rather than as the panel's red word on the call (bw-8nwh.1).
   */
  const [keyRefused, setKeyRefused] = useState(false);
  /**
   * Which of the two things that can fail put the words in the red panel.
   *
   * The panel re-reads itself every few seconds, and a read that works used to
   * clear the panel — including the words a push had just failed with, five
   * seconds after the user pressed the button (bw-8qrr.1). A push also moves
   * the git directory, so the watcher fired a read at once and the failure was
   * regularly gone before it could be read at all: pressing Push and being
   * told nothing was the everyday result.
   *
   * So a read clears only what a read put there. What an operation failed with
   * stays until the user does something else, which is the next time it
   * could possibly be out of date.
   */
  const faultFrom = useRef<'a read' | 'an operation' | null>(null);

  /**
   * Ask git where things stand: the working tree, and the one commit at the
   * top of it.
   *
   * The history itself belongs to the pane below, which reads it under
   * whatever search is in its box (bw-g6zy.4). What is still read here is the
   * last saved change alone, because ticking Amend with nothing written yet
   * offers its wording — one commit, not a page of them.
   *
   * Both questions at once because they are drawn together, and both
   * cancelled together: a rail that was shut, or pointed at another project,
   * is not owed the answer to a question nobody is asking.
   */
  const read = useCallback(
    async (signal?: AbortSignal, quietly?: boolean) => {
      if (!path) return;
      // A read nobody asked for does not spin the refresh button or grey it
      // out. The panel now reads on its own — when the repository moves, when
      // the window comes back, and slowly while it is on screen — and a
      // spinner flickering every few seconds beside numbers that did not
      // change reads as the panel doing something, not as it being current.
      if (!quietly) setReading(true);
      try {
        // Asked together, read status first: when both fail, the status
        // answer is the one that says whether there is a repository at all.
        const log = git.log(path, quietly ? { limit: 1 } : { limit: 1, fresh: true }, signal);
        log.catch(() => {});
        // The status goes through the shared reader so that the file tree
        // beside this rail, drawn from the same answer on the same rule,
        // does not run git a second time a few milliseconds later
        // (bw-o5i3.4). A read the user asked for — a refresh, or the read
        // after a stage or a commit — asks for a fresh one, because the
        // point of reading again after a write is to see the write.
        const state = await readRepositoryStatus(path, { fresh: !quietly });
        const head = await log;
        if (signal?.aborted) return;
        setNoRepository(false);
        setGone(false);
        setStatus(state);
        setLastCommit(head.commits[0] ?? null);
        if (faultFrom.current !== 'an operation') {
          setFault(null);
          faultFrom.current = null;
        }
      } catch (trouble) {
        if (signal?.aborted) return;
        if (folderMissing(trouble)) {
          setGone(true);
          setStatus(null);
          setLastCommit(null);
          if (faultFrom.current !== 'an operation') {
            setFault(null);
            faultFrom.current = null;
          }
          return;
        }
        if (notARepository(trouble)) {
          // Not a failure to read about: there is nothing to read yet.
          setNoRepository(true);
          setStatus(null);
          setLastCommit(null);
          if (faultFrom.current !== 'an operation') {
            setFault(null);
            faultFrom.current = null;
          }
          return;
        }
        setFault(gitSaid(trouble));
        faultFrom.current = 'a read';
      } finally {
        if (!quietly && !signal?.aborted) setReading(false);
      }
    },
    [path],
  );

  useEffect(() => {
    if (!shown) return;
    const stop = new AbortController();
    void read(stop.signal);
    return () => stop.abort();
  }, [read, shown]);

  // The worktree made again from the chat box comes back here too.
  useEffect(() => {
    const again = () => void read();
    window.addEventListener(FOLDER_FIXED, again);
    return () => window.removeEventListener(FOLDER_FIXED, again);
  }, [read]);

  /**
   * What this checkout could move to, read again whenever it moves — a branch
   * made in a terminal a minute ago has to be in the list, and the one just
   * switched to has to be the one showing (bw-ov7a.8).
   *
   * It is asked for on its own rather than beside the status: the panel is
   * drawn from what git says about the working tree, and a repository whose
   * branch list cannot be read is still a repository whose changes are worth
   * showing.
   */
  useEffect(() => {
    if (!path || !shown) {
      setBranches([]);
      return;
    }
    const stop = new AbortController();
    void (async () => {
      try {
        const lines = await git.branches(path, stop.signal);
        if (!stop.signal.aborted) setBranches(lines.branches);
      } catch {
        if (!stop.signal.aborted) setBranches([]);
      }
    })();
    return () => stop.abort();
  }, [path, shown, status?.branch]);

  /**
   * Staying current: the git directory moving, the window being come back to,
   * and the slow look for a working-tree edit no watcher can see. The rule for
   * all three — and the one-read-at-a-time that keeps a burst of events from
   * racing itself — is `useRepositoryReads`, which the diff that stands in for
   * the transcript shares with this panel (bw-rx1y.5).
   *
   * Quietly: a read nobody asked for does not spin the refresh button.
   */
  const quietly = useCallback(async () => {
    await read(undefined, true);
  }, [read]);
  useRepositoryReads(shown ? path : null, quietly);

  /**
   * One thing that changes the repository, and then a fresh look at it. The
   * answer is never guessed at from what was asked for: staging a file that is
   * also modified in the working tree leaves it in BOTH groups, and only git
   * knows that.
   */
  const act = useCallback(
    async (
      told: Telling,
      run: (passphrase?: string) => Promise<unknown>,
      unlockWith?: string,
    ) => {
      if (!path) return;
      setBusy(true);
      setFault(null);
      faultFrom.current = null;
      // Raised before the call and not after it, because the toast IS the
      // wait: a push over a slow link is a minute of a reader wondering
      // whether anything at all is happening, and "Pushing" is the answer to
      // that. The same toast then becomes the outcome, so the story is told
      // once rather than twice (bw-8qrr.2).
      const telling: DeedReport = told.quiet
        ? quietlyOn(told.deed, told.note)
        : reportOn(told.deed, told.note);
      try {
        const action = told.deed;
        const row = (action === 'stage' || action === 'unstage') && told.note && motionAllowed()
          ? fileRow(action, told.note) : null;
        const top = row?.getBoundingClientRect().top;
        const answer = await run(unlockWith);
        if (top !== undefined && told.note && (action === 'stage' || action === 'unstage')) {
          movedFile.current = { root: path, file: told.note, action, top };
        }
        setLocked(null);
        setKeyRefused(false);
        telling.worked(told.ended?.(answer) ?? told.note);
        await read();
      } catch (trouble) {
        if (wantsAKey(trouble)) {
          // Nothing has gone wrong yet: the call is waiting on a key, and the
          // way on is the prompt. So no fault is set — see the form below —
          // and the toast is released rather than left spinning behind a dialog
          // that is now the thing the user is being asked about.
          telling.letGo();
          setLocked({ told, run });
          // Only the second and later goes are a refusal of what was typed;
          // the first is the call finding the key locked in the first place.
          setKeyRefused(unlockWith !== undefined);
        } else {
          const said = gitSaid(trouble);
          telling.failed(said);
          setFault(said);
          faultFrom.current = 'an operation';
          setLocked(null);
          setKeyRefused(false);
        }
      } finally {
        // Cleared after the call on either outcome.
        setPassphrase('');
        setBusy(false);
      }
    },
    [path, read],
  );

  /**
   * Saying no to the key, whichever way it is said.
   *
   * Cancel, Escape and a press on the dim behind the dialog are one word, so
   * they are one function: the call is released, what was typed is dropped,
   * and the refusal sentence goes with it. Nothing is reported, because
   * nothing went wrong — the user simply decided not to.
   */
  const waveOffTheKey = useCallback(() => {
    setLocked(null);
    setPassphrase('');
    setKeyRefused(false);
  }, []);

  const save = useCallback(async (thenPush = false) => {
    if (!path) return;
    const words = message.trim();
    if (!words) return;
    setBusy(true);
    setFault(null);
    faultFrom.current = null;
    const telling = reportOn(amend ? 'amend' : 'commit', shortened(words));
    try {
      // Said only when it is meant: an ordinary commit is the very call it
      // always was, amend and all left off the wire.
      if (amend) await git.commit(path, words, true);
      else await git.commit(path, words);
      animateAction(committed.current, 'commit', [
        { scale: '0 1', opacity: 1 },
        { scale: '1 1', opacity: 1, offset: .7 },
        { scale: '1 1', opacity: 0 },
      ], 560);
      // Emptied only once it is saved: a box cleared on the way out loses what
      // the writer typed the moment git refuses the commit. The amend goes off
      // with it, so the next commit is an ordinary one unless it is asked for
      // again.
      setMessage('');
      setAmend(false);
      telling.worked();
    } catch (trouble) {
      const said = gitSaid(trouble);
      telling.failed(said);
      setFault(said);
      faultFrom.current = 'an operation';
      setBusy(false);
      return;
    }
    if (!thenPush) {
      await read();
      setBusy(false);
      return;
    }
    // The push is its own operation with its own toast, so a commit that
    // worked is never reported as failed because the push after it was.
    const publish = status?.upstream == null;
    await act(
      {
        deed: 'push',
        note: `${status?.branch ?? 'HEAD'} → ${status?.pushTo ?? status?.upstream ?? 'origin'}`,
      },
      (key) => git.push(path, publish, key),
    );
  }, [path, message, amend, read, act, status]);

  /**
   * Ask before throwing work away, and only then do it.
   *
   * Everything destructive in this panel goes through here, so there is one
   * place that decides what asking looks like and one shape of answer.
   */
  const askFirst = useCallback(
    (said: string, verb: string, told: Telling, run: () => Promise<unknown>) => {
      setAsking({ said, verb, told, run });
    },
    [],
  );

  /**
   * Turning the amend on with nothing typed borrows the last commit's subject,
   * so the common case — rewriting what was just saved, preserving its wording —
   * is a tick and a press rather than retyping a line that is on the screen
   * already. Anything the writer has typed is left exactly as it is.
   */
  /**
   * A plain click on a file's name, answered before the chip listeners hear it.
   * Capture runs from the outside in, so this is the only place the diff can
   * take the click ahead of the Files tab; anything else goes on to them.
   */
  const { onClickCapture: openChip } = paths.chips;
  const clicked = useCallback(
    (event: React.MouseEvent) => {
      const named =
        onShowFile && !event.altKey && event.target instanceof Element
          ? event.target.closest('[data-git-show]')
          : null;
      const file = named?.getAttribute('data-git-show');
      if (!onShowFile || !file) {
        openChip(event);
        return;
      }
      event.stopPropagation();
      event.preventDefault();
      onShowFile(file);
    },
    [onShowFile, openChip],
  );

  const wantAmend = useCallback(
    (wanted: boolean) => {
      setAmend(wanted);
      if (wanted && message.trim() === '' && lastCommit) setMessage(lastCommit.subject);
    },
    [message, lastCommit],
  );

  if (!path) {
    return (
      <p className="px-3 py-3 text-xs text-muted-foreground" data-testid="git-no-project">
        No project folder
      </p>
    );
  }

  if (gone) {
    return <WorktreeMissing sessionId={sessionId} cwd={path} className="min-h-0 flex-1 justify-center" />;
  }

  if (noRepository) {
    return (
      <div
        className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 px-4 py-6 text-center"
        data-testid="git-no-repository"
      >
        <FolderGit2 className="size-6 text-t-faint" aria-hidden="true" />
        <div className="flex flex-col gap-1">
          <p className="text-sm font-medium text-t-primary">Not a Git repository</p>
          <p className="text-xs text-muted-foreground">Initialize a repository to track changes.</p>
        </div>
        <Button
          size="sm"
          variant="primary"
          disabled={busy}
          data-testid="git-init"
          onClick={() => void act({ deed: 'init' }, () => git.init(path))}
        >
          Initialize repository
        </Button>
        {fault && (
          <Panel
            tone="danger"
            className="w-full whitespace-pre-wrap break-words text-left font-mono text-[11px] text-danger"
            data-testid="git-error"
          >
            {fault}
          </Panel>
        )}
      </div>
    );
  }

  // Absent on an answer from before the server said it, and then the panel
  // draws what it always drew.
  const hasRemote = status?.hasRemote !== false;
  // Nothing to amend before the first commit.
  const hasCommits = status?.hasCommits !== false;
  // Local branches first, then the remote ones nothing here follows yet:
  // picking one of those makes the local branch that follows it.
  const local = branches.filter((branch) => !branch.isRemote);
  const branchChoices = [
    ...local.map((branch) => ({ value: branch.name, label: branch.name })),
    ...branches
      .filter(
        (branch) =>
          branch.isRemote
          && !local.some(
            (mine) =>
              mine.upstream === branch.name
              || mine.name === branch.name.slice(branch.name.indexOf('/') + 1),
          ),
      )
      .map((branch) => ({ value: branch.name, label: branch.name, hint: 'Remote' })),
  ];
  const stashes = status?.stashes ?? 0;
  const operation = status?.operation ?? null;
  const canPush = hasRemote && !status?.detached;
  const ahead = status?.ahead ?? 0;
  const behind = status?.behind ?? 0;
  /** Whether the branch has an upstream to pull from and push to. */
  const following = Boolean(status?.upstream);
  const staged = status?.staged ?? [];
  const unstaged = status?.unstaged ?? [];
  const untracked = status?.untracked ?? [];
  const conflicted = status?.conflicted ?? [];
  const canCommit = !busy && message.trim() !== '' && (amend || staged.length > 0);
  const clean =
    status !== null &&
    staged.length === 0 &&
    unstaged.length === 0 &&
    untracked.length === 0 &&
    conflicted.length === 0;

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="git-view" {...paths.chips} onClickCapture={clicked}>
      {paths.menu}
      {/* Two panes with a divider between them, rather than the one column
          this view used to be. What is above the divider is the working tree
          and what is below it is the history; each scrolls inside itself, so
          a long list of changed files can no longer push the message box, the
          Commit button or the whole history off the bottom of the rail
          (bw-g6zy.3). */}
      <SplitColumn
        storageKey={path || 'git'}
        label="Resize panels"
        bottomCollapsed={folded('history')}
        top={
          <>
      {/* The line of work. How far it is from its upstream is written on the
          buttons that close the gap: what Pull would bring, what Push would
          send. */}
      <div className="flex flex-col gap-1.5 px-3 py-2" data-testid="git-branch">
        {/* Tight against the icon on purpose: the picker beside it carries its
            own room inside, so the eye reads one gap between the two and not
            two gaps added together (bw-r9vq.1). */}
        <div className="flex items-center gap-1">
          <BranchIcon className="size-3.5 shrink-0 text-t-tertiary" aria-hidden="true" />
          {/* The branch is where you change it, not just where it is written:
              a person who works in branches had to leave the app for a
              terminal to move between them (bw-ov7a.8). It keeps the name's
              own place and weight on the line — no border, no fill — so the
              row reads as it always did until it is pressed. The room inside
              it is its own — pulling it back out with a negative margin put the
              ring over the icon (bw-r9vq.1) — so the name sits a little further
              along the line than it used to and the ring has daylight on both
              sides. */}
          <Picker
            label="Branch"
            data-testid="git-branch-name"
            appearance="inline"
            className="min-w-0 flex-1"
            placeholder={status?.branch ?? '—'}
            searchPlaceholder="Search branches"
            empty="No results"
            value={status?.branch ?? ''}
            disabled={busy || reading || !path}
            choices={branchChoices}
            onChange={(branch) => {
              if (!path || branch === status?.branch) return;
              const remote = branches.some((known) => known.isRemote && known.name === branch);
              void act({ deed: 'checkout', note: branch }, () =>
                remote ? git.trackBranch(path, branch) : git.checkout(path, branch),
              );
            }}
            action={{
              label: 'Create branch',
              onSelect: (typed) => {
                setNamed(typed);
                setNaming({
                  title: 'Create branch',
                  label: 'Name',
                  verb: 'Create',
                  told: (name) => ({ deed: 'branch', note: name }),
                  run: (name) => git.createBranch(path, name),
                });
              },
            }}
          />
          {status?.detached && (
            <Badge size="xs" variant="warning" appearance="light" data-testid="git-detached">
              Detached
            </Badge>
          )}
          {onFlipDiff && (
            <ToolButton
              icon={<FileDiff />}
              label={diffOpen ? 'Hide diff' : 'Show diff'}
              emphasis={diffOpen ? 'loud' : 'quiet'}
              data-testid="git-diff-toggle"
              aria-pressed={diffOpen}
              onClick={onFlipDiff}
            />
          )}
          <Button
            size="xs"
            mode="icon"
            variant="ghost"
            disabled={busy || reading}
            aria-label="Refresh"
            data-testid="git-refresh"
            onClick={() => void read()}
          >
            <RefreshCw className={cn(reading && 'animate-spin motion-reduce:animate-none')} aria-hidden="true" />
          </Button>
          {/* What is used now and then, kept out of the way: the rail is
              narrow, and a row of buttons for these took a line of it. */}
          {status !== null && (!clean || stashes > 0 || (hasCommits && !operation)) && (
            <DropdownMenu>
              <Tooltip label="More actions">
                <DropdownMenuTrigger asChild>
                  <Button
                    size="xs"
                    mode="icon"
                    variant="ghost"
                    disabled={busy}
                    aria-label="More actions"
                    data-testid="git-more"
                  >
                    <MoreHorizontal aria-hidden="true" />
                  </Button>
                </DropdownMenuTrigger>
              </Tooltip>
              <DropdownMenuContent align="end">
                {!clean && (
                  <DropdownMenuItem
                    data-testid="git-stash"
                    onSelect={() =>
                      void act(
                        {
                          deed: 'stash',
                          note: howManyFiles(staged.length + unstaged.length + untracked.length),
                        },
                        () => git.stash(path),
                      )
                    }
                  >
                    <Archive aria-hidden="true" />
                    Stash
                  </DropdownMenuItem>
                )}
                {stashes > 0 && (
                  <DropdownMenuItem
                    data-testid="git-pop-stash"
                    data-count={stashes}
                    onSelect={() => void act({ deed: 'pop' }, () => git.popStash(path))}
                  >
                    <ArchiveRestore aria-hidden="true" />
                    Restore stash
                    <span className="ml-auto tabular-nums text-t-faint">{stashes}</span>
                  </DropdownMenuItem>
                )}
                {hasCommits && !operation && (
                  <DropdownMenuItem
                    data-testid="git-undo-commit"
                    onSelect={() =>
                      askFirst(
                        // Nothing ahead of an upstream means the commit is
                        // already on the remote, and taking it back here
                        // leaves the two apart.
                        following && ahead === 0
                          ? 'Undo the last commit? Its changes stay staged. This commit is already pushed, so the branch will be behind the remote.'
                          : 'Undo the last commit? Its changes stay staged.',
                        'Undo',
                        { deed: 'undo', note: lastCommit ? shortened(lastCommit.subject) : undefined },
                        async () => {
                          const undone = await git.undoCommit(path);
                          // Its wording goes back in the box, unless
                          // something has been written there since.
                          setMessage((was) => (was.trim() === '' ? undone.message : was));
                        },
                      )
                    }
                  >
                    <Undo2 aria-hidden="true" />
                    Undo last commit
                  </DropdownMenuItem>
                )}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>
        {/* Talking to the shared copy uses the keys and credential helper the
            user's own setup already carries — the app stores nothing.

            Drawn as outline buttons, at the size the Commit button below them
            is drawn at. They used to be bare bold words on the panel's own
            background — one of them without even an icon — sitting directly
            above a solid filled pill, so the only three things in the view
            that reach the network did not read as things you could press at
            all (bw-8dp8.10). Outline gives them an edge, a fill and the same
            height as Commit; it does not give them Commit's fill, because
            saving is the action this panel is for and it has to stay the
            loudest thing in it. Equal thirds of the row, so the three read as
            one set rather than three stray words. */}
        <div className="flex items-center gap-1.5">
          {!hasRemote && (
            <Button
              size="sm"
              variant="outline"
              className="flex-1"
              disabled={busy}
              data-testid="git-add-remote"
              onClick={() => {
                setNamed('');
                setNaming({
                  title: 'Add remote',
                  label: 'Remote URL',
                  placeholder: 'https://example.com/repo.git',
                  verb: 'Add',
                  told: (url) => ({ deed: 'remote', note: url }),
                  run: (url) => git.addRemote(path, url),
                });
              }}
            >
              <Plus aria-hidden="true" />
              Add remote
            </Button>
          )}
          {hasRemote && (
          <Button
            size="sm"
            variant="outline"
            className="flex-1"
            disabled={busy}
            data-testid="git-fetch"
            onClick={() =>
              void act(
                {
                  deed: 'fetch',
                  note: status?.upstream ?? 'origin',
                  // git says nothing worth reading on a fetch; where the
                  // branch stands afterwards is the whole of what was wanted,
                  // and the server counts it for us.
                  ended: (answer) => {
                    const stood = answer as { ahead?: number; behind?: number } | undefined;
                    return `${stood?.ahead ?? 0} ahead · ${stood?.behind ?? 0} behind`;
                  },
                },
                (key) => git.fetch(path, key),
              )
            }
          >
            <CloudDownload aria-hidden="true" />
            Fetch
          </Button>
          )}
          {hasRemote && following && (
          <Tooltip label={status?.upstream ? `Pull from ${status.upstream}` : undefined} wrapperClassName="flex flex-1">
          <Button
            size="sm"
            variant="outline"
            className="flex-1"
            disabled={busy}
            data-testid="git-pull"
            onClick={() =>
              void act(
                { deed: 'pull', note: `${status?.upstream ?? 'origin'} → ${status?.branch ?? 'HEAD'}` },
                (key) => git.pull(path, key),
              )
            }
          >
            <Download aria-hidden="true" />
            Pull
            {/* What a pull would bring. Nothing is drawn at zero, but the
                count is still on the element for anything reading it. */}
            <span
              className={cn('tabular-nums', behind === 0 && 'hidden')}
              data-testid="git-behind"
              data-count={behind}
            >
              {behind}
            </span>
            <span className="sr-only">
              {' commits from '}
              <span data-testid="git-upstream">{status?.upstream}</span>
            </span>
          </Button>
          </Tooltip>
          )}
          {canPush && (
          <Tooltip label={following ? `Push to ${status?.pushTo ?? status?.upstream}` : undefined} wrapperClassName="flex flex-1">
          <Button
            size="sm"
            variant="outline"
            className="flex-1"
            disabled={busy}
            data-testid="git-push"
            onClick={() =>
              void act(
                // Where git will really write, which is not always what the
                // branch follows (bw-xp12.2).
                {
                  deed: 'push',
                  note: `${status?.branch ?? 'HEAD'} → ${status?.pushTo ?? status?.upstream ?? 'origin'}`,
                },
                (key) => git.push(path, status?.upstream === null, key),
              )
            }
          >
            <Upload aria-hidden="true" />
            {following ? 'Push' : 'Publish branch'}
            <span
              className={cn('tabular-nums', (ahead === 0 || !following) && 'hidden')}
              data-testid="git-ahead"
              data-count={ahead}
            >
              {ahead}
            </span>
            {/* Where git will really write, which is not always what the
                branch follows (bw-xp12.2). */}
            {status?.pushTo && (
              <span className="sr-only">
                {' commits to '}
                <span data-testid="git-push-to">{status.pushTo}</span>
              </span>
            )}
          </Button>
          </Tooltip>
          )}
        </div>
      </div>

      {/* Everything that can grow without limit, and nothing else. The branch
          above it and the message box below it stay where they are put; only
          this scrolls, which is what keeps the Commit button on screen under a
          list of any length at all (bw-g6zy.3). */}
      <div
        ref={changes}
        className="min-h-0 flex-1 overflow-y-auto divide-y divide-border/60"
        data-testid="git-changes"
      >

      {/* The way out of a refusal a key could clear (bw-k778), asked for in
          the app's own modal dialog rather than as a strip wedged into the
          panel (bw-ahf2.1). A rail 320px wide had the box for a passphrase
          sitting between the Push button and the list of changes, where it
          could be scrolled out of sight while the call it belongs to waits;
          asking for something is not a row in a list, and the app already has
          one way of asking, which every other question in it uses.

          It is still drawn in place of git's words, not above them (bw-8nwh.1):
          a locked key is not
          a failure the user has to read about, it is a question, and the
          panel used to answer a press of Push with a red block of ssh's stderr
          — the same three lines whether the key is locked, missing or refused
          — sitting over a box asking for a passphrase. Nothing has gone wrong
          that the next keystroke does not fix, so nothing is put in red. The
          red panel is kept for what it is for: a passphrase that opened
          nothing says so quietly below, in the prompt it belongs to, and only
          a failure no key would clear drops the prompt and shows git's words.
          Cancelling leaves the view as it was, with no error behind it.

          Nothing here is remembered. The field empties on every outcome, the
          app never writes the passphrase down, and the server keeps it only
          for the one call it is sent with. */}
      <Dialog
        open={locked !== null}
        onOpenChange={(wanted) => {
          // Escape, the cross and a press on the dim behind all mean Cancel,
          // and go through the one function that means it.
          if (!wanted) waveOffTheKey();
        }}
      >
        <DialogContent
          className="w-[90vw] gap-3 border-b-default bg-surface-raised sm:max-w-md"
          data-testid="git-passphrase"
        >
          {/* Not the same words as the field's own label, deliberately: the
              dialog is named by its title, so a title reading "SSH key
              passphrase" would give the box and the field inside it the same
              accessible name and leave "the passphrase field" ambiguous to a
              screen reader and to anything looking for it by that name. */}
          <DialogHeader>
            <DialogTitle className="text-base text-t-primary">Unlock SSH key</DialogTitle>
            <DialogDescription>The passphrase is used once and not saved.</DialogDescription>
          </DialogHeader>
          <form
            className="flex flex-col gap-3"
            onSubmit={(sending) => {
              sending.preventDefault();
              if (!locked) return;
              // Put away before the call, not after it (bw-8qrr.2). The push
              // the passphrase unlocks is the long part of the evening — a
              // large one runs for minutes — and the dialog used to sit there
              // for all of it with its field greyed out and nothing moving,
              // which reads as an app that has hung rather than one that is
              // working. The wait belongs in the toast `act` raises, where it
              // can be watched from anywhere on the page; a refused key brings
              // the prompt straight back with the reason in it.
              const { told, run } = locked;
              const typed = passphrase;
              setLocked(null);
              setPassphrase('');
              void act(told, run, typed);
            }}
          >
            <div className="flex flex-col gap-1.5">
              <label htmlFor="git-passphrase-field" className="text-xs font-medium text-t-secondary">
                Passphrase
              </label>
              <Input
                id="git-passphrase-field"
                data-testid="git-passphrase-field"
                type="password"
                autoFocus
                autoComplete="off"
                value={passphrase}
                disabled={busy}
                onChange={(typing) => setPassphrase(typing.target.value)}
              />
              {keyRefused && (
                <p className="text-[11px] text-danger" data-testid="git-passphrase-refused">
                  Incorrect passphrase. Try again.
                </p>
              )}
            </div>
            <DialogFooter className="gap-2">
              <Button
                type="button"
                size="sm"
                variant="ghost"
                disabled={busy}
                data-testid="git-unlock-cancel"
                onClick={waveOffTheKey}
              >
                Cancel
              </Button>
              <Button
                type="submit"
                size="sm"
                disabled={busy || passphrase.length === 0}
                data-testid="git-unlock"
              >
                Unlock
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      <Dialog
        open={naming !== null}
        onOpenChange={(wanted) => {
          if (!wanted) setNaming(null);
        }}
      >
        {naming && (
          <DialogContent
            className="w-[90vw] gap-3 border-b-default bg-surface-raised sm:max-w-md"
            data-testid="git-name-dialog"
          >
            <DialogHeader>
              <DialogTitle className="text-base text-t-primary">{naming.title}</DialogTitle>
              {/* The title says it all; the description is for screen readers. */}
              <DialogDescription className="sr-only">{naming.label}</DialogDescription>
            </DialogHeader>
            <form
              className="flex flex-col gap-3"
              onSubmit={(sending) => {
                sending.preventDefault();
                const typed = named.trim();
                if (!typed) return;
                const { told, run } = naming;
                setNaming(null);
                void act(told(typed), () => run(typed));
              }}
            >
              <div className="flex flex-col gap-1.5">
                <label htmlFor="git-name-field" className="text-xs font-medium text-t-secondary">
                  {naming.label}
                </label>
                <Input
                  id="git-name-field"
                  data-testid="git-name-field"
                  autoFocus
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={naming.placeholder}
                  value={named}
                  onChange={(typing) => setNamed(typing.target.value)}
                />
              </div>
              <DialogFooter className="gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  data-testid="git-name-cancel"
                  onClick={() => setNaming(null)}
                >
                  Cancel
                </Button>
                <Button
                  type="submit"
                  size="sm"
                  disabled={busy || named.trim() === ''}
                  data-testid="git-name-confirm"
                >
                  {naming.verb}
                </Button>
              </DialogFooter>
            </form>
          </DialogContent>
        )}
      </Dialog>

      {/* The one thing that stands between a press and work that cannot be got
          back, and now the app's own modal dialog rather than a red strip in
          the panel (bw-ahf2.1). A strip could be scrolled past, and sat in the
          same column as the rows it was about — a question about throwing work
          away should stop the user, which is what a modal is for. It says
          what would go, in the words of the thing itself, and the button that
          agrees is the only red one in it. Keep is the way out and does nothing
          at all; so is Escape. It is the library's confirmation window, so a
          press on the dim behind it does not count as an answer. */}
      <AlertDialog
        open={asking !== null}
        onOpenChange={(wanted) => {
          if (!wanted) setAsking(null);
        }}
      >
        {asking && (
          <AlertDialogContent
            className="w-[90vw] gap-3 border-b-default bg-surface-raised sm:max-w-md"
            data-testid="git-confirm-dialog"
          >
            <AlertDialogHeader>
              <AlertDialogTitle className="text-base text-t-primary">{asking.verb}</AlertDialogTitle>
              <AlertDialogDescription className="break-words">{asking.said}</AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter className="gap-2">
              <AlertDialogCancel
                className={buttonVariants({ variant: 'ghost', size: 'sm' })}
                disabled={busy}
                data-testid="git-confirm-cancel"
              >
                Cancel
              </AlertDialogCancel>
              <AlertDialogAction
                className={buttonVariants({ variant: 'destructive', size: 'sm' })}
                disabled={busy}
                data-testid="git-confirm"
                onClick={() => {
                  const { run, told } = asking;
                  setAsking(null);
                  void act(told, () => run());
                }}
              >
                {asking.verb}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        )}
      </AlertDialog>

      {fault && (
        <div className="px-3 py-2">
          {/* git's sentence, wrapped and whole, in the monospace it was written
              in — a path or a sha broken across a line is worse than useless. */}
          <Panel tone="danger" className="whitespace-pre-wrap break-words font-mono text-[11px] text-danger" data-testid="git-error">
            {fault}
          </Panel>
        </div>
      )}

      {/* The way out of a merge or rebase that stopped, on its own line above
          the groups, and only while one is under way. */}
      {status !== null && operation && (
        <div className="flex flex-wrap items-center gap-1 px-3 py-1.5" data-testid="git-tree-actions">
          {/* The way out of, or on from, a merge or rebase that stopped. Going
              on is offered only once nothing is left in conflict; a merge is
              gone on with by committing, so it has no button of its own. */}
          {operation && (
            <Button
              size="xs"
              variant="ghost"
              className="text-danger"
              disabled={busy}
              data-testid="git-abort"
              onClick={() =>
                askFirst(
                  `Abort the ${operation}? Changes made during the ${operation} will be lost.`,
                  `Abort ${operation}`,
                  { deed: 'abort', note: operation },
                  () => git.operation(path, 'abort'),
                )
              }
            >
              <X aria-hidden="true" />
              {`Abort ${operation}`}
            </Button>
          )}
          {operation && operation !== 'merge' && conflicted.length === 0 && (
            <Button
              size="xs"
              variant="ghost"
              disabled={busy}
              data-testid="git-continue"
              onClick={() =>
                void act({ deed: 'continue', note: operation }, () => git.operation(path, 'continue'))
              }
            >
              <Play aria-hidden="true" />
              {`Continue ${operation}`}
            </Button>
          )}
        </div>
      )}

      {shown && conflicted.length > 0 && (
        <Section
          title="Conflicts"
          count={conflicted.length}
          testId="git-conflicted"
          collapsed={folded('conflicted')}
          onToggle={() => flip('conflicted')}
        >
          <FileRows
            files={conflicted}
            keyOf={(file) => file.path}
            testId="git-conflicted-rows"
            row={(file) => (
              <FileLine
                showsDiff={Boolean(onShowFile)}
                path={file.path}
                absolute={under(path, file.path)}
                state="conflicted"
                action="stage"
                label="Mark as resolved"
                busy={busy}
                onAct={() =>
                  void act({ deed: 'stage', quiet: true, note: file.path }, () =>
                    git.stage(path, [file.path]),
                  )
                }
                extra={
                  <>
                    {(['ours', 'theirs'] as const).map((side) => (
                      <Tooltip key={side} label={`Accept ${SIDES[side]} change in ${file.path}`}>
                        <Button
                          size="xs"
                          variant="ghost"
                          className="h-5 px-1 text-[10px]"
                          disabled={busy}
                          aria-label={`Accept ${SIDES[side]} change in ${file.path}`}
                          data-testid={`git-accept-${side}`}
                          onClick={() =>
                            void act({ deed: 'resolve', quiet: true, note: file.path }, () =>
                              git.resolve(path, [file.path], side),
                            )
                          }
                        >
                          {side === 'ours' ? 'Current' : 'Incoming'}
                        </Button>
                      </Tooltip>
                    ))}
                  </>
                }
              />
            )}
          />
        </Section>
      )}

      {shown && staged.length > 0 && (
        <Section
          title="Staged changes"
          count={staged.length}
          testId="git-staged"
          collapsed={folded('staged')}
          onToggle={() => flip('staged')}
          actions={
            <Button
              size="xs"
              variant="ghost"
              className="h-5 px-1 text-[10px]"
              disabled={busy}
              data-testid="git-unstage-all"
              onClick={() =>
                void act(
                  { deed: 'unstage', quiet: true, note: howManyFiles(staged.length) },
                  () => git.unstageAll(path),
                )
              }
            >
              <Minus aria-hidden="true" />
              Unstage all
            </Button>
          }
        >
          <FileRows
            files={staged}
            keyOf={(file) => file.path}
            testId="git-staged-rows"
            row={(file) => (
              <FileLine
                showsDiff={Boolean(onShowFile)}
                path={file.path}
                absolute={under(path, file.path)}
                state={file.status}
                from={file.origPath}
                action="unstage"
                label="Unstage"
                busy={busy}
                onAct={() =>
                  void act({ deed: 'unstage', quiet: true, note: file.path }, () =>
                    git.unstage(path, [file.path]),
                  )
                }
                extra={
                  <Tooltip label={`Discard changes to ${file.path}`}>
                    <Button
                      size="xs"
                      mode="icon"
                      variant="ghost"
                      disabled={busy}
                      aria-label={`Discard changes to ${file.path}`}
                      data-testid="git-discard-staged"
                      onClick={() =>
                        askFirst(
                          // A file added since the last commit has nothing to
                          // go back to, so discarding it deletes it.
                          file.status === 'added'
                            ? `Discard ${file.path}? The file will be deleted. This can’t be undone.`
                            : `Discard changes to ${file.path}? This can’t be undone.`,
                          'Discard',
                          { deed: 'discard', note: file.path },
                          () =>
                            git.discardStaged(
                              path,
                              // A rename is two paths: the new one goes, the
                              // old one comes back.
                              file.origPath ? [file.path, file.origPath] : [file.path],
                            ),
                        )
                      }
                    >
                      <Undo2 aria-hidden="true" />
                    </Button>
                  </Tooltip>
                }
              />
            )}
          />
        </Section>
      )}

      {shown && unstaged.length > 0 && (
        <Section
          title="Changes"
          count={unstaged.length}
          testId="git-unstaged"
          collapsed={folded('unstaged')}
          onToggle={() => flip('unstaged')}
          actions={
            <>
              {/* One button for both groups it stages: it used to be drawn on
                  each, doing the same thing twice. */}
              <Button
                size="xs"
                variant="ghost"
                className="h-5 px-1 text-[10px]"
                disabled={busy}
                data-testid="git-stage-all"
                onClick={() => void act({ deed: 'stage', quiet: true }, () => git.stageAll(path))}
              >
                <Plus aria-hidden="true" />
                Stage all
              </Button>
              {/* Everything back to the last saved change, and every new file
                  gone with it. What the project ignores is kept — this is not
                  the button that eats somebody's .env. */}
              <Button
                size="xs"
                variant="ghost"
                className="h-5 px-1 text-[10px] text-danger"
                disabled={busy}
                data-testid="git-discard-all"
                onClick={() =>
                  askFirst(
                    'Discard all changes? New files will be deleted. Ignored files are kept. This can’t be undone.',
                    'Discard all',
                    { deed: 'discard', note: howManyFiles(unstaged.length + untracked.length) },
                    () => git.discardAll(path),
                  )
                }
              >
                <Trash2 aria-hidden="true" />
                Discard all
              </Button>
            </>
          }
        >
          <FileRows
            files={unstaged}
            keyOf={(file) => file.path}
            testId="git-unstaged-rows"
            row={(file) => (
              <FileLine
                showsDiff={Boolean(onShowFile)}
                path={file.path}
                absolute={under(path, file.path)}
                state={file.status}
                from={file.origPath}
                action="stage"
                label="Stage"
                busy={busy}
                onAct={() =>
                  void act({ deed: 'stage', quiet: true, note: file.path }, () =>
                    git.stage(path, [file.path]),
                  )
                }
                extra={
                  <Tooltip label={`Discard changes to ${file.path}`}>
                    <Button
                      size="xs"
                      mode="icon"
                      variant="ghost"
                      disabled={busy}
                      aria-label={`Discard changes to ${file.path}`}
                      data-testid="git-discard"
                      onClick={() =>
                        askFirst(
                          `Discard changes to ${file.path}? This can’t be undone.`,
                          'Discard',
                          { deed: 'discard', note: file.path },
                          () => git.discard(path, [file.path]),
                        )
                      }
                    >
                      <Undo2 aria-hidden="true" />
                    </Button>
                  </Tooltip>
                }
              />
            )}
          />
        </Section>
      )}

      {shown && untracked.length > 0 && (
        <Section
          title="Untracked"
          count={untracked.length}
          testId="git-untracked"
          collapsed={folded('untracked')}
          onToggle={() => flip('untracked')}
          // Stage all sits on Changes; with no changes it sits here instead.
          actions={unstaged.length === 0 ? <>
              {/* One button for both groups it stages: it used to be drawn on
                  each, doing the same thing twice. */}
              <Button
                size="xs"
                variant="ghost"
                className="h-5 px-1 text-[10px]"
                disabled={busy}
                data-testid="git-stage-all"
                onClick={() => void act({ deed: 'stage', quiet: true }, () => git.stageAll(path))}
              >
                <Plus aria-hidden="true" />
                Stage all
              </Button>
            </> : undefined}
        >
          <FileRows
            files={untracked}
            keyOf={(file) => file.path}
            testId="git-untracked-rows"
            row={(file) => (
              <FileLine
                showsDiff={Boolean(onShowFile)}
                path={file.path}
                absolute={under(path, file.path)}
                state="untracked"
                action="stage"
                label="Stage"
                busy={busy}
                onAct={() =>
                  void act({ deed: 'stage', quiet: true, note: file.path }, () =>
                    git.stage(path, [file.path]),
                  )
                }
                extra={
                  <Tooltip label={`Delete ${file.path}`}>
                    <Button
                      size="xs"
                      mode="icon"
                      variant="ghost"
                      disabled={busy}
                      aria-label={`Delete ${file.path}`}
                      data-testid="git-remove"
                      onClick={() =>
                        askFirst(
                          `Delete ${file.path}? This can’t be undone.`,
                          'Delete',
                          { deed: 'remove', note: file.path },
                          () => git.remove(path, [file.path]),
                        )
                      }
                    >
                      <Trash2 aria-hidden="true" />
                    </Button>
                  </Tooltip>
                }
              />
            )}
          />
        </Section>
      )}

      {clean && (
        <p className="px-3 py-3 text-xs text-muted-foreground" data-testid="git-clean">
          No changes
        </p>
      )}

      </div>

      <div className="relative shrink-0 border-t border-border/60" data-testid="git-compose">
      <span ref={committed} aria-hidden className="pointer-events-none absolute inset-x-0 top-0 h-1 origin-left bg-success opacity-0" />
      <Section
        title="Commit"
        actions={
          <>
            {/* Written from what is staged, by the agent chosen in Settings.
                It only fills the box: nothing is committed until Commit is
                pressed, and what is written there can be changed first. */}
            <Tooltip label={staged.length === 0 ? 'Stage changes to generate a message' : 'Generate message'}>
              <Button
                size="xs"
                mode="icon"
                variant="ghost"
                disabled={busy || staged.length === 0}
                aria-label="Generate message"
                data-testid="git-generate-message"
                onClick={() =>
                  void act({ deed: 'generate', note: howManyFiles(staged.length) }, async () => {
                    const written = await git.generateMessage(path);
                    setMessage(written.message);
                  })
                }
              >
                <Sparkles aria-hidden="true" />
              </Button>
            </Tooltip>
          </>
        }
      >
        <Textarea
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          rows={3}
          placeholder="Message"
          aria-label="Commit message"
          data-testid="git-commit-message"
          className="min-h-16 resize-none text-xs"
          onKeyDown={(pressed) => {
            // Ctrl+Enter, or Cmd+Enter on a Mac, commits from the keyboard.
            if (pressed.key !== 'Enter' || !(pressed.ctrlKey || pressed.metaKey)) return;
            pressed.preventDefault();
            if (canCommit) void save();
          }}
        />
        {/* Rewriting the last saved change rather than adding one. A tick
            and not a second button, because it changes what Commit does
            instead of being a different thing to press — and it says so, on
            the button, before it is pressed. */}
        {/* The row, not the tick, is what a thumb lands on. A sixteen-pixel
            box can only grow an invisible target as far as the padding of the
            rail it sits in, and this rail's is twelve — two short of the floor
            (bw-e3dw.6). Its own words are right beside it and toggle it, so the
            line they share is the target, and it is the floor tall. */}
        {hasCommits && (
        <label className="flex min-h-11 items-center gap-1.5 text-[11px] text-muted-foreground">
          <Checkbox
            checked={amend}
            disabled={busy}
            data-testid="git-amend"
            onCheckedChange={(wanted) => wantAmend(wanted === true)}
          />
          Amend last commit
        </label>
        )}
        <div className="flex items-center gap-1.5">
          <Button
            size="sm"
            variant="primary"
            className="min-w-0 flex-1"
            // Nothing picked is not a commit git will make, and a button that
            // exists to hand back git's refusal is a button that should not have
            // been pressed. The count says why it is out. An amend is the one
            // exception: rewording the last saved change picks nothing up, and
            // git makes that commit perfectly happily.
            disabled={!canCommit}
            data-testid="git-commit"
            onClick={() => void save()}
          >
            {amend
              ? 'Amend last commit'
              : staged.length > 0
                ? `Commit ${staged.length} file${staged.length === 1 ? '' : 's'}`
                : 'Commit'}
          </Button>
          {/* Committing and sending it in one press. Not offered for an amend:
              a rewritten commit that was already pushed needs a force, and
              that is not something to do in passing. */}
          {canPush && !amend && (
            <Button
              size="sm"
              variant="outline"
              disabled={!canCommit}
              data-testid="git-commit-push"
              onClick={() => void save(true)}
            >
              Commit and push
            </Button>
          )}
        </div>
      </Section>
      </div>
          </>
        }
        bottom={
          <>
            <div className={cn('shrink-0 px-3 pt-2', folded('history') && 'pb-2')}>
              <Button
                type="button"
                size="xs"
                variant="ghost"
                className="-ml-1 h-5 w-full justify-start gap-1 px-1 text-[11px] font-medium uppercase tracking-wide text-muted-foreground"
                aria-expanded={!folded('history')}
                data-testid="git-history-toggle"
                onClick={() => flip('history')}
              >
                <ChevronRight
                  className={cn(
                    'size-3 shrink-0 transition-transform motion-reduce:transition-none',
                    !folded('history') && 'rotate-90',
                  )}
                  aria-hidden="true"
                />
                History
              </Button>
            </div>
            {/* Folded, the history is not read at all. */}
            {!folded('history') && (
              <CommitLog
                path={path}
                shown={shown}
                openSha={openCommit ?? null}
                onOpen={(made) => onShowCommit?.(made.sha)}
                onLeave={onShowWorkingTree}
              />
            )}
          </>
        }
      />
    </div>
  );
}
