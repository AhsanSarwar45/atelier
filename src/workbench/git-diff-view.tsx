/**
 * What this chat's own worktree has changed, drawn where the transcript sits
 * (bw-rx1y.5).
 *
 * The rail already says WHICH files changed; a person reading "what has this
 * agent done" then wants the lines, and until now that meant leaving the app
 * for a terminal or an editor. So the diff takes the centre of the chat rather
 * than a third column: the rail is 320px and the conversation is the only
 * other thing on the screen worth the width.
 *
 * It is one section per file, collapsible, because a working tree with thirty
 * changed files in it is a list to scan before it is a diff to read — the
 * heading line (name, status, +N −M) is the answer to most questions, and the
 * lines are there for the one file the user actually cares about.
 *
 * The table is the edit card's table (`diff-table.tsx`), the rows come from the
 * server's hunks through `hunksToRows`, the status chip is the rail's own
 * `STATUS_LOOK`, and the file name is a `PathChip` — the same badge a file
 * named in a message gets, opened by the same one capture listener. Nothing
 * here draws a diff, a chip or a colour of its own.
 */
'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { useVirtualizer } from '@tanstack/react-virtual';
import { ChevronRight, Columns2, Rows2 } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Row } from '@/components/ui/row';
import { git, type GitCommitDetail, type GitDiffFile } from '@/lib/api';
import { cn } from '@/lib/utils';
import { languageOf } from '@/workbench/colouring';
import { CommitDetails } from '@/workbench/commit-details';
import { DiffTable } from '@/workbench/diff-table';
import { gitSaid, notARepository, STATUS_LOOK, under } from '@/workbench/git-view';
import { hunksToRows } from '@/workbench/line-diff';
import { PathChip } from '@/workbench/path-chip';
import { usePathActions } from '@/workbench/path-menu';
import { bytesWords } from '@/workbench/storage-rules';
import { useRepositoryReads } from '@/workbench/use-repository-reads';

/**
 * How many files open themselves, and how long a file may be before it does
 * not.
 *
 * A worktree an agent has been working in all afternoon can carry fifty
 * changed files and tens of thousands of changed lines; drawing every one of
 * them expanded is a page nobody asked for and a browser that stops answering
 * while it lays them out. So the first files open — which is what a reader
 * wants when there are three of them, the common case — and the rest, and any
 * one file long enough to be a document in itself, wait for a click and say so.
 */
const OPEN_AT_MOST = 20;
const LONG_ENOUGH_TO_WAIT = 2_000;

/**
 * How many files a diff may hold before the column draws a screenful of them
 * at a time.
 *
 * Under this every section is mounted, which is what an ordinary worktree is
 * and what keeps a plain column plainly scrollable. Over it the column draws
 * the sections it can see and holds the scroll open with a spacer around them.
 *
 * The number this exists for: a checkout git reported 5,104 changed and
 * untracked paths for put 74,318 nodes in the document and cost one long task
 * of 1,622 ms just to open one file's diff — about a third of a millisecond a
 * heading, so a hundred milliseconds is somewhere near three hundred of them.
 * Two hundred leaves room for a slower machine and is far past any worktree a
 * person is reading rather than scanning (bw-o5i3.5).
 */
const MANY_FILES = 200;

/**
 * A shut heading's height before one has been measured, and the sections kept
 * mounted either side of the window.
 *
 * Only a starting guess: an open section is as tall as its diff, so every
 * drawn section measures itself and the virtualiser corrects as it goes.
 */
const FILE_GUESS = 44;
const FILE_OVERSCAN = 6;

/** One changed file: its heading line, and its lines behind that line's click. */
function FileDiff({
  root,
  unified,
  file,
  open,
  onFlip,
  commit,
  marked,
  onLoad,
}: {
  root: string;
  unified: boolean;
  file: GitDiffFile;
  open: boolean;
  onFlip: () => void;
  commit: string | null;
  /** Load a file the diff left out (`file.omitted`). */
  onLoad: (file: string) => void;
  /** The lines a reference asked for, when it asked for some in this file. */
  marked: DiffFocus | null;
}) {
  // Worked out once a file: the read below runs every five seconds and the
  // rows are what the colouring is worked out from, so a file nothing has
  // happened to must come back as the same rows or every open diff on the
  // screen is coloured again on every tick (bw-o5i3.3).
  const rows = useMemo(() => (file.binary ? [] : hunksToRows(file.hunks)), [file]);
  const look = STATUS_LOOK[file.status];
  return (
    // `gap-1.5` and not `gap-1`: the disclosure line below is 24px painted and
    // takes its thumb floor as a reach band around it (bw-e3dw.18), and the
    // band's last pixel was being drawn over by the table underneath — the
    // row measured 43 of the 44 it is supposed to have. Two more pixels of
    // room between a file's name and its lines, which nothing else notices,
    // give the target the whole of it (tests/e2e/the-app-on-a-phone.spec.ts).
    <div data-testid="git-diff-file" data-path={file.path} data-open={open} className="flex flex-col gap-1.5 px-3 py-2">
      {/* The disclosure is the tool row's disclosure: a quiet row that
          is the whole line, with a chevron that turns. The chip inside it is
          not a second button — the container's capture listener answers the
          chip's click and stops it before this button ever hears it, which is
          the same arrangement the transcript's tool rows use (bw-khe.13). */}
      <Row
        look="quiet"
        gap="md"
        inset="none"
        data-reach="row"
        data-testid="git-diff-file-toggle"
        onClick={onFlip}
      >
        <ChevronRight className={cn('h-3 w-3 shrink-0 transition-transform', open && 'rotate-90')} />
        <span className="min-w-0 truncate">
          <PathChip absolute={under(root, file.path)} raw={file.path} line={1} look="badge" />
        </span>
        {file.oldPath && (
          <span className="min-w-0 shrink truncate font-mono text-[11px] text-t-faint">← {file.oldPath}</span>
        )}
        <Badge size="xs" variant={look.tone} appearance="light" aria-hidden="true">
          {look.word}
        </Badge>
        {/* Why a long file starts shut, said on the line where the user is
            wondering why it is shut. */}
        {!open && rows.length > LONG_ENOUGH_TO_WAIT && (
          <span data-testid="git-diff-long" className="shrink-0 text-[11px] text-t-faint">
            long, click to expand
          </span>
        )}
        {file.omitted ? (
          // Said on the heading line, so a shut section says it too, and in
          // place of the counts, which are not known for a file not read.
          <span data-testid="git-diff-omitted" className="ml-auto shrink-0 text-[11px] text-t-faint">
            {file.omitted === 'large'
              ? `Not shown: ${bytesWords(file.bytes ?? 0)}`
              : 'Not shown: too many untracked files'}
          </span>
        ) : (
          <span data-testid="git-diff-counts" className="ml-auto shrink-0 tabular-nums font-mono text-[11px]">
            <span className="text-success">+{file.additions}</span>{' '}
            <span className="text-danger">−{file.deletions}</span>
          </span>
        )}
      </Row>
      {open && (
        file.omitted ? (
          <div className="pl-5">
            <Button size="xs" variant="outline" data-testid="git-diff-load" onClick={() => onLoad(file.path)}>
              Load file
            </Button>
          </div>
        ) : file.binary ? (
          <p data-testid="git-diff-binary" className="pl-5 text-[11px] text-muted-foreground">
            Binary file
          </p>
        ) : rows.length === 0 ? (
          <p data-testid="git-diff-unchanged" className="pl-5 text-[11px] text-muted-foreground">
            Renamed, contents unchanged
          </p>
        ) : (
          /* No height of its own, up to a point: the column below scrolls, so
             a file is read by scrolling the page rather than by scrolling a
             box inside a page that also scrolls. Past six hundred rows the
             table takes a height and scrolls itself, because drawing that many
             rows costs the whole hundred milliseconds and everything else on
             the screen waits for it (bw-o5i3.3). A box inside a box is worse
             to read than a page; a screen that will not answer is worse than
             either. Where the line falls, and why, is in DiffTable. */
          <Panel tone="frame" inset="none" className="overflow-hidden">
            {/* The path the table copies with is the repository-relative one
                the chat's own worktree knows this file by, which is the path a
                reference has to carry for the agent to find it again. */}
            <DiffTable
              unified={unified}
              rows={rows}
              language={languageOf(file.path)}
              path={file.path}
              root={root}
              commit={commit}
              marked={marked}
              onCollapse={onFlip}
            />
          </Panel>
        )
      )}
    </div>
  );
}

/**
 * The files just read, with the ones nothing has happened to given back as
 * the objects they already were.
 *
 * A diff is re-read every five seconds. Every read parses fresh objects, and
 * everything downstream — the rows, the colouring, the memo that is supposed
 * to hold both — is keyed on their identity, so without this every open file
 * on the screen is parsed and coloured again on every tick for no news at all.
 * The comparison is the file's own summary first — a changed file almost
 * always counts differently — and only then the text of its hunks, walked
 * rather than stringified so that a worktree of thousands of them costs a
 * comparison and not a second copy of itself.
 */
function unchanged(old: GitDiffFile, now: GitDiffFile): boolean {
  if (
    old.status !== now.status ||
    old.additions !== now.additions ||
    old.deletions !== now.deletions ||
    old.binary !== now.binary ||
    old.oldPath !== now.oldPath ||
    old.hunks.length !== now.hunks.length
  ) {
    return false;
  }
  for (let at = 0; at < old.hunks.length; at++) {
    const was = old.hunks[at]!;
    const is = now.hunks[at]!;
    if (was.oldStart !== is.oldStart || was.newStart !== is.newStart || was.lines.length !== is.lines.length) {
      return false;
    }
    for (let line = 0; line < was.lines.length; line++) {
      if (was.lines[line]!.kind !== is.lines[line]!.kind || was.lines[line]!.text !== is.lines[line]!.text) {
        return false;
      }
    }
  }
  return true;
}

function sameAgain(before: GitDiffFile[] | null, now: GitDiffFile[]): GitDiffFile[] {
  if (!before) return now;
  const had = new Map(before.map((file) => [file.path, file]));
  return now.map((file) => {
    const old = had.get(file.path);
    return old && unchanged(old, file) ? old : file;
  });
}

/** The files the user has collapsed, and the ones collapsed by default. */
function firstShape(files: GitDiffFile[]): Record<string, boolean> {
  const shape: Record<string, boolean> = {};
  files.forEach((file, at) => {
    const rows = file.binary ? 0 : hunksToRows(file.hunks).length;
    // A file left out has nothing to lay out, and open is where its Load is.
    shape[file.path] = Boolean(file.omitted) || (at < OPEN_AT_MOST && rows <= LONG_ENOUGH_TO_WAIT);
  });
  return shape;
}

/**
 * A file the user picked in the Git panel. `asked` tells a second click on
 * the same file from the first, so it scrolls there again.
 */
export interface DiffFocus {
  path: string;
  asked: number;
  /**
   * Lines to scroll to and mark, as a `@diff:` reference names them
   * (bw-v79ny.1): counted in the new version, or with `side: 'old'` in the
   * old one. None for the file as a whole.
   */
  line?: number | null;
  endLine?: number | null;
  side?: 'new' | 'old';
}

export interface GitDiffViewProps {
  path: string | null;
  focus?: DiffFocus | null;
  /**
   * One commit to draw instead of the working tree (bw-g6zy.5). The pane is
   * the same pane either way — the same sections, the same colouring, the same
   * virtualiser — because a commit's patch and a working tree's are the same
   * shape and drawing them twice would only mean two of everything to keep in
   * step.
   */
  commit?: string | null;
  /** Open another commit, which is what a parent's name in the header does. */
  onShowCommit?: (sha: string) => void;
  /** Go back to the working tree. */
  onShowWorkingTree?: () => void;
}

export function GitDiffView({
  path,
  focus = null,
  commit = null,
  onShowCommit,
  onShowWorkingTree,
}: GitDiffViewProps) {
  // Every file name in here is a chip like any other, so the one set of
  // handlers that answers a chip anywhere in the app answers these too.
  const { chips, menu } = usePathActions();
  const [files, setFiles] = useState<GitDiffFile[] | null>(null);
  const [unified, setUnified] = useState(false);
  const [fault, setFault] = useState<string | null>(null);
  /** The folder has no repository, so there is no diff to draw at all. */
  const [noRepository, setNoRepository] = useState(false);
  /** Who made the commit being shown, when the pane is showing one. */
  const [made, setMade] = useState<GitCommitDetail | null>(null);
  /**
   * Which sections are open, kept by path so that a re-read — and there is one
   * every five seconds — does not discard what the user opened or shut.
   * A file the user has said nothing about is not in here at all, and takes
   * the answer `firstShape` gives it.
   */
  const [said, setSaid] = useState<Record<string, boolean>>({});
  /** What the user was shown before, so a new file is opened by the rule. */
  const shape = useRef<Record<string, boolean>>({});
  /** The last pick already answered, so a re-read does not scroll again. */
  const reached = useRef<number | null>(null);
  /** The section to bring into view once it has been drawn open. */
  const [bringing, setBringing] = useState<string | null>(null);
  const column = useRef<HTMLDivElement>(null);
  /**
   * Files the diff left out that the reader loaded, by path. Each re-read of
   * the diff leaves them out again, so they are loaded again with it, and
   * only they: the reader asked for these and no others.
   */
  const [loaded, setLoaded] = useState<Record<string, GitDiffFile>>({});
  const wanted = useRef<Set<string>>(new Set());

  const loadOne = useCallback(
    async (file: string, signal?: AbortSignal) => {
      if (!path) return;
      wanted.current.add(file);
      try {
        const [one] = (await git.diffFile(path, file, signal)).files;
        if (signal?.aborted) return;
        setLoaded((before) => {
          const next = { ...before };
          if (one) next[file] = before[file] && unchanged(before[file], one) ? before[file] : one;
          else delete next[file];
          return next;
        });
      } catch (trouble) {
        if (signal?.aborted) return;
        setFault(gitSaid(trouble));
      }
    },
    [path],
  );

  const read = useCallback(
    async (signal?: AbortSignal) => {
      if (!path) return;
      try {
        // A commit is read once and never changes; the working tree is read
        // again every few seconds because it does. Both come back as the same
        // list of files, so everything below this line is unaware of which it
        // is looking at.
        const answer = commit ? await git.show(path, commit, signal) : null;
        const changed = answer ? answer.files : (await git.diff(path, signal)).files;
        if (signal?.aborted) return;
        if (!answer) {
          for (const file of changed) {
            if (file.omitted && wanted.current.has(file.path)) void loadOne(file.path, signal);
          }
        }
        shape.current = { ...firstShape(changed), ...shape.current };
        setFiles((before) => sameAgain(before, changed));
        setMade(answer ? answer.commit : null);
        setFault(null);
        setNoRepository(false);
      } catch (trouble) {
        if (signal?.aborted) return;
        // git's words for a missing repository are its whole usage text.
        if (notARepository(trouble)) {
          setNoRepository(true);
          setFault(null);
          return;
        }
        setFault(gitSaid(trouble));
      }
    },
    [path, commit, loadOne],
  );

  // A new worktree is a new diff: nothing the user said about the old one's
  // files means anything about this one's. (The parent also keys this
  // component on the path, so this is the belt to that's braces.)
  useEffect(() => {
    shape.current = {};
    setSaid({});
    setLoaded({});
    wanted.current = new Set();
    setFiles(null);
    setMade(null);
    setFault(null);
    setNoRepository(false);
  }, [path, commit]);

  useEffect(() => {
    const stop = new AbortController();
    void read(stop.signal);
    return () => stop.abort();
  }, [read]);

  const quietly = useCallback(async () => {
    await read();
  }, [read]);
  // A commit is fixed: nothing that happens to the repository afterwards
  // changes what it did, so the slow look and the watcher are for the working
  // tree alone.
  useRepositoryReads(commit ? null : path, quietly);

  const shown = useMemo(
    () => (files ?? []).map((file) => (file.omitted && loaded[file.path]) || file),
    [files, loaded],
  );
  const many = shown.length > MANY_FILES;
  // Counted zero while the list is short: the hook cannot be called
  // conditionally, and a virtualiser over nothing measures nothing.
  const virtual = useVirtualizer({
    count: many ? shown.length : 0,
    getScrollElement: () => column.current,
    estimateSize: () => FILE_GUESS,
    getItemKey: (index) => shown[index]!.path,
    overscan: FILE_OVERSCAN,
  });

  // A pick is answered once the file is on screen: the diff may still be on
  // its first read when the panel's click arrives. A file the user shut, or
  // one long enough to start shut, is opened, because they asked to read it.
  useEffect(() => {
    if (!focus || reached.current === focus.asked) return;
    if (!files?.some((file) => file.path === focus.path)) return;
    reached.current = focus.asked;
    setSaid((before) => ({ ...before, [focus.path]: true }));
    setBringing(focus.path);
  }, [focus, files]);

  // Runs after the render that opened the section, so the scroll lands on
  // where the heading is with its lines drawn and not where it was before.
  useEffect(() => {
    if (bringing === null) return;
    // A section that is not drawn cannot be scrolled to: while the column is
    // drawing a screenful at a time, the virtualiser is the one that knows
    // where the file is and it is asked by number instead.
    const at = many ? shown.findIndex((file) => file.path === bringing) : -1;
    if (at >= 0) virtual.scrollToIndex(at, { align: 'start' });
    else {
      const drawn = [...(column.current?.querySelectorAll<HTMLElement>('[data-testid="git-diff-file"]') ?? [])].find(
        (one) => one.dataset.path === bringing,
      );
      drawn?.scrollIntoView?.({ block: 'start' });
    }
    setBringing(null);
  }, [bringing, many, shown, virtual]);

  const flip = useCallback((file: string, now: boolean) => {
    setSaid((before) => ({ ...before, [file]: !now }));
  }, []);

  const section = (file: GitDiffFile) => {
    const open = said[file.path] ?? shape.current[file.path] ?? true;
    const marked = focus && focus.path === file.path && focus.line ? focus : null;
    return (
      <FileDiff
        unified={unified}
        root={path ?? ''}
        file={file}
        open={open}
        onFlip={() => flip(file.path, open)}
        commit={commit}
        marked={marked}
        onLoad={(one) => void loadOne(one)}
      />
    );
  };

  return (
    <div
      ref={column}
      data-testid="git-diff-view"
      // One set of listeners for every file badge under it, exactly as the
      // transcript does it: the chip carries the address and these answer the
      // click and the right-click, so no chip anywhere in the app needs a
      // handler of its own. A right-click that missed a chip is left alone, so
      // the table's own copy-on-selection is untouched (bw-gr8y.8).
      {...chips}
      className="flex min-h-0 flex-1 flex-col overflow-y-auto"
    >
      {menu}
      {shown.length > 0 && (
        <div className="hidden shrink-0 justify-end px-2 pt-1 md:flex">
          <Button type="button" variant="ghost" size="xs" data-testid="diff-layout"
            onClick={() => setUnified(previous => !previous)}>
            {unified ? <><Columns2 aria-hidden />Show split diff</> : <><Rows2 aria-hidden />Show unified diff</>}
          </Button>
        </div>
      )}
      {made && (
        <CommitDetails
          commit={made}
          files={shown}
          onOpen={onShowCommit}
          onLeave={onShowWorkingTree}
        />
      )}
      {fault && (
        <div className="px-3 py-2">
          {/* git's sentence, wrapped and whole, in the monospace it was written
              in — a path or a sha broken across a line is worse than useless. */}
          <Panel
            tone="danger"
            className="whitespace-pre-wrap break-words font-mono text-[11px] text-danger"
            data-testid="git-diff-error"
          >
            {fault}
          </Panel>
        </div>
      )}
      {noRepository && (
        <p data-testid="git-diff-no-repository" className="p-6 text-center text-[12px] text-muted-foreground">
          Not a git repository
        </p>
      )}
      {/* The first read says nothing at all. It takes a moment on a large
          repository, and a spinner that flashes and goes is more movement than
          news. */}
      {files !== null && files.length === 0 && !fault && (
        <p data-testid="git-diff-empty" className="p-6 text-center text-[12px] text-muted-foreground">
          {commit ? 'No changes in this commit' : 'No changes'}
        </p>
      )}
      {!many && shown.map((file) => <div key={file.path}>{section(file)}</div>)}
      {many && (
        // `shrink-0`: the column is a flex column, and a flex child is free to
        // shrink past the height it was given — the spacer reserving a quarter of
        // a million pixels of scroll height was being squashed to the height of
        // what happened to be drawn, so nothing below the first screenful could
        // be scrolled to at all.
        <div
          data-testid="git-diff-window"
          className="relative w-full shrink-0"
          style={{ height: `${virtual.getTotalSize()}px` }}
        >
          {virtual.getVirtualItems().map((item) => (
            // No height of its own: `measureElement` reads the height the
            // section came out at — a shut heading and an open diff are
            // nothing like each other — and the virtualiser lays the rest out
            // against that, so opening one pushes its neighbours down.
            <div
              key={item.key}
              data-index={item.index}
              ref={virtual.measureElement}
              className="absolute left-0 top-0 w-full"
              style={{ transform: `translateY(${item.start}px)` }}
            >
              {section(shown[item.index]!)}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
