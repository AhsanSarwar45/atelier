'use client';

/**
 * The Files tab: the project's own files, beside a view of the one being read.
 *
 * This is the room (bw-g3o3.4). What it settles is everything the tree in the
 * rail and the viewer in the centre have to agree about: which checkout the
 * files are being read out of, how wide the rail is, and that both survive a
 * reload. The tree (`file-tree.tsx`) stands in the rail (bw-g3o3.12).
 *
 * The viewer side is the strip of open files and, under it, the file itself:
 * text in CodeMirror (bw-g3o3.17) and everything else as the thing it is
 * (`file-preview.tsx`). The selected file stays in the URL, so a link
 * still opens exactly what it names; what the strip holds is only which files
 * are open and which of them are pinned, remembered per project so a reader
 * comes back to the set they were working in.
 *
 * Below `md` the rail is not a column at all: it is a sheet over the viewer,
 * with a scrim and a toggle on the bar, exactly as the chat's two rails are
 * (`chat-tab.tsx`, `chat-right-rail.tsx`). A 288px rail beside a 390px screen
 * left the file 102px to be read in — a text file showed a fifth of its line,
 * the Markdown preview drew its heading one letter to a line, and the viewer's
 * own edit/copy/open/reveal buttons were off the right of the pane. That is the
 * complaint this tab was opened on (bw-e3dw.2).
 *
 * The root matters more than it looks. A project with worktrees has the same
 * file at several paths at once, on different branches, and a tree that quietly
 * assumed the project's own checkout would show a reader the wrong copy of the
 * file they were sure they had just edited. So it is a choice, made in the one
 * place the files are shown, and remembered per project.
 */

import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';

import { useSearchParams } from 'next/navigation';

import { PanelLeft, PanelRight, PanelRightClose, Search } from 'lucide-react';

import { TabLead, TabTrail, ToolButton } from '@/components/shell';
import { Picker } from '@/components/ui/picker';
import { Sheet, SheetContent } from '@/components/ui/sheet';
import { useRouter } from '@/hooks/use-router';
import { useShutOnNavigation } from '@/hooks/use-shut-on-navigation';
import { addressWith } from '@/lib/address';
import * as api from '@/lib/api';
import type { GitTree } from '@/lib/api';
import { isPhoneScreen, usePhoneScreen } from '@/lib/screen-width';
import { cn } from '@/lib/utils';
import { useOpenSearch } from '@/search/opener';
import { ChatRightRail, useRightRail } from '@/workbench/chat-right-rail';
import { DEVICE_PREFERENCES } from '@/workbench/device-preferences';
import { FileActions, FileHeader } from '@/workbench/file-header';
import { FilePreview, PREVIEWS_NEEDING_TEXT, previewKind, viewerDraws } from '@/workbench/file-preview';
import FileTree from '@/workbench/file-tree';
import { FileViewer, type ViewedFile } from '@/workbench/file-viewer';
import { GitDiffView, type DiffFocus } from '@/workbench/git-diff-view';
import {
  closing,
  closingCurrent,
  diffTabKey,
  diffTabOf,
  moveFile,
  openFilesFrom,
  openFilesKey,
  pinning,
  type OpenFile,
  type OpenFiles,
} from '@/workbench/open-files';
import { OpenFilesStrip } from '@/workbench/open-files-strip';
import { parseDiffId, relativeToRoot } from '@/workbench/references';
import { ResizeDivider, DEFAULT_PANEL_WIDTH, rememberedPanelWidth } from '@/workbench/resize-divider';
import { useUnsavedPaths } from '@/workbench/unsaved-files';
import { useFolderReads } from '@/workbench/use-folder-reads';

/** How wide the file rail is, the same key whichever project is open. */
export const FILES_RAIL_WIDTH = 'workbench.files-rail-width';

/** Which checkout this project's files are read out of. One key per project. */
export function filesRootKey(projectId: string | null): string {
  return `workbench.files-root.${projectId ?? 'unknown'}`;
}

/** Narrower than this and there is no viewer left to speak of. */
const MIN_VIEWER_WIDTH = 320;

/** The one view this tab's right column offers. Hoisted so it is one array. */
const GIT_ONLY = ['git'] as const;

export interface FilesTabProps {
  /** The project whose remembered root this is. Null while it is being read. */
  projectId: string | null;
  /** The project's own checkout — the root everything falls back to. */
  projectPath: string | null;
  /**
   * The tab the address names: a file, absolute, or a diff's key
   * (`diffTabKey`), or null when it names none.
   */
  file: string | null;
  /** The line of that file to land on, counted from one. */
  line: number | null;
}

/**
 * The checkouts the picker offers: the project first, then its worktrees in the
 * order git gave them.
 *
 * Kept apart from the drawing because "the project is always first, and is
 * always there even when git said nothing" is the rule the fallback below
 * depends on, and it is worth proving without a screen.
 */
export function rootsAmong(trees: GitTree[], projectPath: string): GitTree[] {
  const main = trees.filter((tree) => tree.isMain);
  const rest = trees.filter((tree) => !tree.isMain);
  if (main.length > 0) return [...main, ...rest];
  // In a bare-repository layout no checkout is git's main working tree. Put
  // the project's own linked worktree first instead of synthesizing a duplicate.
  const normalizedProject = projectPath.replace(/\/+$/, '');
  const own = rest.find((tree) => tree.path.replace(/\/+$/, '') === normalizedProject);
  if (own) {
    return [own, ...rest.filter((tree) => tree !== own)];
  }
  // Git could not be loaded, or this project is no repository at all. The folder
  // itself is still a folder full of files, so it is still offered.
  return [{ name: folderName(projectPath), path: projectPath, branch: null, isMain: true, dirty: false, ahead: 0, behind: 0 }, ...rest];
}

/** The last segment of a path — what a checkout is called on screen. */
export function folderName(path: string): string {
  const parts = path.replace(/\/+$/, '').split('/');
  return parts[parts.length - 1] || path;
}

/**
 * The root actually shown: the remembered one while it is still among the
 * checkouts, and the project otherwise.
 *
 * A worktree is a folder somebody can delete from a terminal, and a remembered
 * path that no longer exists is a tab that reads an empty tree and says nothing
 * about why. Falling back to the project is the one root that cannot go away
 * while the project itself is open.
 */
export function rootShown(roots: GitTree[], remembered: string | null, projectPath: string): string {
  if (remembered && roots.some((root) => root.path === remembered)) return remembered;
  return roots.find((root) => root.isMain)?.path ?? projectPath;
}

export default function FilesTab({ projectId, projectPath, file: current, line }: FilesTabProps) {
  /** The diff the tab in front is showing, when it is a diff. */
  const diffTab = useMemo(() => diffTabOf(current), [current]);
  /** The file the tab in front is showing, when it is a file. */
  const file = diffTab ? null : current;
  const router = useRouter();
  const params = useSearchParams();
  const openSearch = useOpenSearch();
  const [width, setWidth] = useState(() => rememberedPanelWidth(FILES_RAIL_WIDTH));
  const [trees, setTrees] = useState<GitTree[]>([]);
  const [remembered, setRemembered] = useState<string | null>(null);

  // Whether the tree is showing. It only decides anything below `md`, where the
  // rail is a sheet; above it the rail is a column and the CSS keeps it drawn
  // whatever this says.
  // On a phone, open the tree only when there is no file to read.
  const [railOpen, setRailOpen] = useState(() => !isPhoneScreen() || !file);
  useShutOnNavigation(useCallback(() => setRailOpen(false), []));
  /*
   * The column on the other edge, which is the chat's own — the same switch,
   * the same width, the same remembered diff (bw-rpgh.5). Only the Git tab is
   * offered here: there is no chat behind this tab to have sent anything away,
   * so an Agents tab would be a tab onto an empty panel. What the user has
   * open is one thing about the app rather than one thing about a tab, so
   * crossing from the chat to the files does not shut it.
   */
  const [rightOpen, flipRight] = useRightRail();
  const phone = usePhoneScreen();
  // What the bar's two buttons name in `aria-controls`: the sheets they open,
  // which is also how a sheet knows a press on its own door is not a press
  // outside it.
  const treeId = useId();
  const gitId = useId();
  /** The file the Git panel last asked the diff to show (bw-pstm.1). */
  const [diffFocus, setDiffFocus] = useState<DiffFocus | null>(null);
  /*
   * A diff is a tab like a file (bw-v79ny.3): it used to stand over whatever
   * file was open, until the small diff button in the Git panel was pressed
   * again, and a reader picking a file in the tree saw nothing happen.
   */
  const showDiff = diffTab !== null;
  const openCommit = diffTab?.commit ?? null;
  const changeWidth = useCallback((next: number) => {
    setWidth(next);
    localStorage.setItem(FILES_RAIL_WIDTH, String(Math.round(next)));
  }, []);

  useEffect(() => {
    setRemembered(localStorage.getItem(filesRootKey(projectId)));
  }, [projectId]);

  useEffect(() => {
    if (!projectPath) return;
    const stop = new AbortController();
    let live = true;
    api.git
      .trees(projectPath, stop.signal)
      .then((answer) => {
        if (live) setTrees(answer.trees);
      })
      .catch(() => {
        // Not a repository, or git would not answer. The project's own folder
        // is still readable, and `rootsAmong` puts it back on its own.
        if (live) setTrees([]);
      });
    return () => {
      live = false;
      stop.abort();
    };
  }, [projectPath]);

  const roots = useMemo(
    () => (projectPath ? rootsAmong(trees, projectPath) : []),
    [trees, projectPath],
  );
  const root = projectPath ? rootShown(roots, remembered, projectPath) : null;

  /**
   * A file picked in the tree goes into the address, never into a state here:
   * the viewer reads it from there, and so does a link somebody pastes to a
   * colleague. The line is dropped, because the line that was right for the
   * file being left is wrong for the one arriving.
   */
  const openFile = useCallback(
    (path: string) => {
      // The sheet's work is done the moment a file is named: left open it would
      // sit over the file it has just opened. Only files come through here —
      // a folder in the tree opens itself and never calls this.
      setRailOpen(false);
      router.push(addressWith(params, { tab: 'files', file: path, line: null }));
    },
    [router, params],
  );

  // Put away, the pick is spent: the diff opened later by its own button must
  // not jump to a file clicked before.
  useEffect(() => {
    if (!showDiff) setDiffFocus(null);
  }, [showDiff]);

  const chooseRoot = useCallback(
    (next: string) => {
      setRemembered(next);
      localStorage.setItem(filesRootKey(projectId), next);
    },
    [projectId],
  );

  // The strip, tagged with the project it was read for: without the tag, the
  // effect below would write the previous project's open files into the new
  // project's key on the render where `projectId` changes.
  const [strip, setStrip] = useState<{ key: string; files: OpenFile[] }>({ key: '', files: [] });

  useEffect(() => {
    if (!projectId) return;
    const key = openFilesKey(projectId);
    const read = () => setStrip({ key, files: openFilesFrom(localStorage.getItem(key)) });
    read();
    window.addEventListener(DEVICE_PREFERENCES, read);
    return () => window.removeEventListener(DEVICE_PREFERENCES, read);
  }, [projectId]);

  useEffect(() => {
    if (!projectId || strip.key !== openFilesKey(projectId)) return;
    localStorage.setItem(strip.key, JSON.stringify(strip.files));
  }, [strip, projectId]);

  // The address names the file being read, so a file arriving in it — a pasted
  // link, a path clicked somewhere else in the app — opens in the preview slot,
  // exactly as a single click in the tree will.
  useEffect(() => {
    if (!current) return;
    setStrip((was) => {
      if (was.files.some((open) => open.path === current)) return was;
      // A diff was asked for by name, never glanced at: it is kept.
      if (diffTabOf(current)) return { ...was, files: [...was.files, { path: current, preview: false }] };
      const slot = was.files.findIndex((open) => open.preview);
      const opened: OpenFile = { path: current, preview: true };
      return {
        ...was,
        files: slot === -1 ? [...was.files, opened] : was.files.map((open, at) => (at === slot ? opened : open)),
      };
    });
  }, [current]);

  const open: OpenFiles = useMemo(() => ({ files: strip.files, current }), [strip.files, current]);

  // The strip's own way of naming a file, beside `openFile` above: the tree
  // pushes, because clicking through a tree is a journey Back should be able
  // to walk; a tab is where the user already is, so it replaces.
  //
  // `tab` is written every time: dropping the last file from an address that
  // never spelled the tab out would otherwise send the user to the board.
  const show = useCallback(
    (path: string | null) => router.replace(addressWith(params, { tab: 'files', file: path, line: null })),
    [router, params],
  );

  /**
   * A path that moved on disk — renamed, or gone — carried through everything
   * this tab has open (bw-5gax.2).
   *
   * A folder is reported as itself, so what was open INSIDE it has to be worked
   * out here, which is right: this is the part that knows what is open. The
   * address is replaced rather than pushed, because the user did not travel
   * anywhere — the file they were already looking at is now called something
   * else, and a Back that returned to a name with nothing behind it would be a
   * dead end.
   */
  const moved = useCallback(
    (from: string, to: string | null) => {
      const under = (path: string) => path === from || path.startsWith(`${from}/`);
      const carried = (path: string) => (to === null ? null : to + path.slice(from.length));
      setStrip((was) => ({
        ...was,
        files: was.files.flatMap((entry) => {
          if (!under(entry.path)) return [entry];
          const next = carried(entry.path);
          return next === null ? [] : [{ ...entry, path: next }];
        }),
      }));
      if (file && under(file)) show(carried(file));
    },
    [file, show],
  );

  const applied = useCallback((next: OpenFiles) => {
    setStrip((was) => ({ ...was, files: next.files }));
    if (next.current !== current) show(next.current);
  }, [current, show]);

  const preview = useCallback((path: string) => { if (path !== current) show(path); }, [current, show]);
  const pin = useCallback((path: string) => applied(pinning(open, path)), [applied, open]);
  const close = useCallback((path: string) => applied(closing(open, path)), [applied, open]);
  const closeCurrent = useCallback(() => applied(closingCurrent(open)), [applied, open]);

  /** The rail's sheets, shut on a phone so the diff they asked for is seen. */
  const clearPhone = useCallback(() => {
    if (!phone) return;
    if (rightOpen) flipRight();
    setRailOpen(false);
  }, [phone, rightOpen, flipRight]);

  /** A diff's tab, opened and kept, and put in front. */
  const openDiff = useCallback(
    (commit: string | null) => {
      clearPhone();
      applied(pinning(open, diffTabKey(commit)));
    },
    [clearPhone, applied, open],
  );

  /**
   * The Git panel's diff button: the uncommitted changes' tab, or, when a diff
   * is already in front, that tab closed again.
   */
  const showTheDiff = useCallback(() => {
    if (current && diffTabOf(current)) applied(closing(open, current));
    else openDiff(null);
  }, [current, open, applied, openDiff]);

  /** A file's name in the Git panel, clicked: the changes' tab, on that file. */
  const showFileInDiff = useCallback(
    (path: string) => {
      openDiff(null);
      setDiffFocus({ path, asked: Date.now() });
    },
    [openDiff],
  );

  /** A commit in the Git panel, pressed: its own tab. */
  const showCommitInDiff = useCallback(
    (sha: string) => {
      setDiffFocus(null);
      openDiff(sha);
    },
    [openDiff],
  );
  const showWorkingTreeInDiff = useCallback(() => openDiff(null), [openDiff]);

  /** The viewer's "Show changes": the changes' tab, on the file being read. */
  const showChangesOf = useCallback(
    (path: string) => showFileInDiff(root ? relativeToRoot(root, path) : path),
    [showFileInDiff, root],
  );

  // A `@diff:` badge clicked anywhere in the app asks for its diff in the
  // address, once: it opens the tab at the lines it names and is dropped.
  const askedDiff = params.get('diff');
  useEffect(() => {
    if (!askedDiff) return;
    const asked = parseDiffId(askedDiff);
    if (!asked) {
      router.replace(addressWith(params, { diff: null }));
      return;
    }
    clearPhone();
    const key = diffTabKey(asked.commit);
    setStrip((was) =>
      was.files.some((one) => one.path === key) ? was : { ...was, files: [...was.files, { path: key, preview: false }] },
    );
    setDiffFocus({ path: asked.path, line: asked.line, endLine: asked.endLine, side: asked.side, asked: Date.now() });
    router.replace(addressWith(params, { tab: 'files', file: key, line: null, diff: null }));
    // Asked once per value; the rest is read as it stands then.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [askedDiff]);

  // Only the views that read as source need the file's text; a video or a PDF
  // is served straight out of the media route and is never read into the page.
  const kind = file ? previewKind(file) : null;
  const wantsText = kind !== null && PREVIEWS_NEEDING_TEXT.includes(kind);
  const [read, setRead] = useState<{ file: ViewedFile | null; error: string | null }>({ file: null, error: null });

  // The file the pending response is for. A read started for one file
  // can still resolve after the user has clicked the next one, and without
  // this the second file would be shown with the first one's text.
  const wanted = useRef(file);
  wanted.current = file;

  const readFile = useCallback(async () => {
    if (!file || !wantsText) return;
    const asked = file;
    try {
      const answer = await api.fs.read(asked);
      if (wanted.current !== asked) return;
      setRead({
        file: answer.kind === 'text'
          ? { kind: 'text', text: answer.text ?? '', truncated: answer.truncated, size: answer.size, sha256: answer.sha256, mtime: answer.mtime }
          : { kind: 'binary', size: answer.size },
        error: null,
      });
    } catch (why: unknown) {
      if (wanted.current !== asked) return;
      setRead({ file: null, error: why instanceof Error ? why.message : 'This file could not be loaded.' });
    }
  }, [file, wantsText]);

  // Read once when the file is named, and again whenever its folder moves. Each
  // fresh read is handed to the viewer, which decides what it means: nothing
  // typed yet and the text takes; something typed and the user is asked
  // (`use-file-edits.ts`). This is what makes a file written from a terminal
  // show up here without a reload, and what makes a save settle.
  const folder = file ? file.slice(0, file.lastIndexOf('/')) : null;
  const readAgain = useFolderReads(wantsText ? folder : null, readFile);

  useEffect(() => {
    // A different file, and nothing of the last one left on screen while the
    // new one is being fetched.
    setRead({ file: null, error: null });
    void readAgain();
  }, [readAgain]);

  // The dots on the strip and the window's "are you sure" are drawn from the
  // one store the viewer marks (`unsaved-files.ts`), so a keystroke into the
  // file being edited does not redraw every tab.
  const unsaved = useUnsavedPaths();
  const dirty = useMemo(() => new Set(unsaved), [unsaved]);

  return (
    // `relative`, because on a phone the rail and its scrim are drawn inside
    // this box rather than over the window: a sheet that covered the bar would
    // bury the toggle that opens it (bw-e3dw.9).
    <div className="relative flex min-h-0 flex-1" data-testid="files-tab" data-root={root ?? undefined}>
      {/* First on the row, ahead of the tab selector: the way into the tree
          opens a whole pane rather than acting on the one already on screen,
          which is why the chat's own [chat-rail-toggle] sits here too
          (bw-81wt.5). Gone above `md`, where the tree is simply there. */}
      <TabLead tab="files">
        <ToolButton
          icon={<PanelLeft />}
          label={railOpen ? 'Hide the file tree' : 'Show the file tree'}
          emphasis={railOpen ? 'loud' : 'quiet'}
          className="md:hidden"
          data-testid="files-rail-toggle"
          data-open={railOpen}
          aria-controls={treeId}
          onClick={() => setRailOpen((showing) => !showing)}
        />
      </TabLead>
      {/* The far right of the bar, mirroring the chat's own: the door to the
          column that says what this checkout has changed (bw-rpgh.5). */}
      <TabTrail tab="files">
        {/* The files' own search, the one Ctrl+K opens here (bw-21a2.8). */}
        <ToolButton icon={<Search />} label="Search files" data-testid="files-open-search" onClick={openSearch} />
        <ToolButton
          icon={rightOpen ? <PanelRightClose /> : <PanelRight />}
          label={rightOpen ? 'Hide Git' : 'Show Git'}
          emphasis={rightOpen ? 'loud' : 'quiet'}
          data-testid="files-right-rail-toggle"
          data-open={rightOpen}
          aria-controls={gitId}
          onClick={flipRight}
        />
      </TabTrail>
      {/* The library's sheet, contained in this box: on a phone a sheet from the
          left edge with its own dimming beside it, over the work area only,
          like the chat's two (bw-e3dw.9); on a wide screen (`docked`) the
          column it has always been. Kept drawn while shut, so the folders
          opened in it stay open and it slides rather than snaps. */}
      <Sheet contained docked={!phone} open={railOpen} onOpenChange={setRailOpen}>
      <SheetContent
        forceMount
        side="left"
        hideClose
        id={treeId}
        aria-label={phone ? 'File tree' : undefined}
        aria-describedby={undefined}
        overlayProps={{ 'data-testid': 'files-rail-scrim', 'data-open': railOpen }}
        data-testid="files-rail"
        data-open={railOpen}
        style={{ '--files-rail-width': `${width}px` } as CSSProperties}
        className={cn(
          // On a phone a sheet from the left edge, filling what the bars left
          // over and taking no width from the viewer, which is what a file is
          // read in. On a wide screen the column it has always been, its width
          // the one the divider drags.
          'z-50 flex h-full shrink-0 flex-col border-r border-border/40 bg-background transition-transform md:relative md:z-30 md:translate-x-0',
          'absolute inset-y-0 left-0 w-72 max-w-[85vw] sm:max-w-[85vw] md:w-[var(--files-rail-width)]',
          railOpen ? 'translate-x-0 shadow-xl' : '-translate-x-full',
        )}
      >
        <div className="shrink-0 border-b border-border/40 p-2">
          <Picker
            label="Root folder"
            data-testid="files-root"
            placeholder="Select a worktree"
            searchPlaceholder="Search worktrees"
            empty="No worktree matches"
            value={root ?? ''}
            onChange={chooseRoot}
            choices={roots.map((tree) => ({
              value: tree.path,
              label: tree.name,
              // The branch, dimmed, is what tells two worktrees of one project
              // apart when their folders are named after the same job.
              hint: tree.isMain ? undefined : (tree.branch ?? 'detached'),
              keywords: tree.path,
            }))}
          />
        </div>
        <div className="flex min-h-0 flex-1 flex-col" data-testid="files-tree-slot">
          <FileTree root={root} selected={file} onOpen={openFile} onMoved={moved} />
        </div>
      </SheetContent>
      </Sheet>
      <ResizeDivider
        side="left"
        value={width}
        onChange={changeWidth}
        maximum={() => (typeof window === 'undefined' ? Infinity : window.innerWidth - MIN_VIEWER_WIDTH)}
      />
      <div
        className="flex min-h-0 min-w-0 flex-1 flex-col"
        data-testid="files-viewer"
        data-file={file ?? undefined}
        data-diff={diffTab ? (diffTab.commit ?? 'working') : undefined}
        data-line={line ?? undefined}
      >
        <OpenFilesStrip
          state={open}
          onPreview={preview}
          onPin={pin}
          onMove={(from, to) => setStrip(previous => ({ ...previous, files: moveFile(previous.files, from, to) }))}
          onClose={close}
          onCloseCurrent={closeCurrent}
          dirty={dirty}
        />
        {/* What this checkout has changed, as a tab of its own in the strip
            (bw-v79ny.3). Keyed on the root, because the open-and-shut state
            inside is kept by file path and a path means nothing in another
            checkout. */}
        {showDiff ? (
          <div data-testid="files-diff-pane" className="flex min-h-0 flex-1 flex-col">
            <GitDiffView
              key={root ?? ''}
              path={root}
              focus={diffFocus}
              commit={openCommit}
              onShowCommit={showCommitInDiff}
              onShowWorkingTree={showWorkingTreeInDiff}
            />
          </div>
        ) : !file || !kind ? (
          <div className="flex min-h-0 flex-1 items-center justify-center">
            <p className="text-sm text-muted-foreground">Select a file</p>
          </div>
        ) : viewerDraws(kind) ? (
          // Text, markdown, binaries with no preview of their own, and files
          // that would not read all go through the viewer, which already says
          // so for each. Markdown is here rather than in the preview so that a
          // `.md` file can be typed into and saved like any other text, with
          // its rendered reading a switch away inside the viewer (bw-tzg0.1).
          <FileViewer
            root={root ?? ''}
            path={file}
            line={line}
            file={read.file}
            loading={read.file === null && read.error === null}
            error={read.error}
            onSaved={() => void readAgain()}
            onEditing={pin}
            onShowChanges={showChangesOf}
          />
        ) : (
          <>
            <FileHeader relative={relativeToRoot(root ?? '', file)}>
              <span className="flex-1" />
              <FileActions path={file} />
            </FileHeader>
            <FilePreview
              path={file}
              kind={kind}
              text={read.file?.kind === 'text' ? read.file.text : ''}
            />
          </>
        )}
      </div>
      <ChatRightRail
        projectId={projectId}
        open={rightOpen}
        view="git"
        views={GIT_ONLY}
        projectPath={root}
        workingIn={root}
        desktopWidth={DEFAULT_PANEL_WIDTH}
        diffOpen={showDiff}
        onFlipDiff={showTheDiff}
        onShowFile={showFileInDiff}
        onShowCommit={showCommitInDiff}
        onShowWorkingTree={showWorkingTreeInDiff}
        openCommit={openCommit}
        onToggle={flipRight}
        id={gitId}
        scrimTestId="files-right-rail-scrim"
      />
    </div>
  );
}
