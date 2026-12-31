'use client';

import { Suspense, useCallback, useEffect, useRef, useState } from 'react';

import dynamic from 'next/dynamic';
import Link from 'next/link';
import { useSearchParams } from 'next/navigation';

import { EllipsisVertical, Folder, Home, ListTodo, MessageSquare } from 'lucide-react';

import { BackLink } from '@/components/back-link';
import { ProjectSwitcher } from '@/components/project-switcher';
import { movedAddress } from '@/components/settings/settings-map';
import { useConfirmDiscard } from '@/components/settings/unsaved-changes';
import { Shell } from '@/components/shell';
import { Button } from '@/components/ui/button';
import { Overlay } from '@/components/ui/overlay';
import { ReadFailed } from '@/components/ui/read-failed';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useProject } from '@/hooks/use-project';
import { useRouter } from '@/hooks/use-router';
import { useTasksOn } from '@/hooks/use-tasks-on';
import { useTheme } from '@/hooks/use-theme';
import { addressWith, showGrids, showTask, stepsOut, whereFrom } from '@/lib/address';
import { forgetUnsaved } from '@/lib/unsaved';
import { projectDir } from '@/lib/utils';
import { SearchOpener } from '@/search/opener';
import { WorkbenchStatus } from '@/workbench/globals';
import { PathsOpenProvider } from '@/workbench/open-path';
import { useShowingFolder } from '@/workbench/terminal-shells';
import { TasksTabCount } from '@/workbench/waiting-count';
// Each tab's code is fetched when that tab is first shown, so the task list
// does not wait on the chat's editor and transcript or the files view (bw-fbzd.4).
// The chat is fetched ahead once the screen is idle, so switching to it is
// still instant.
const loadChatTab = () => import('@/workbench/chat-tab');
/** How long a screen is left to its own reads before the chat is fetched ahead. */
const PRELOAD_AFTER_MS = 4_000;
const ChatTab = dynamic(loadChatTab, { ssr: false });
const FilesTab = dynamic(() => import('@/workbench/files-tab'), { ssr: false });
const TasksTab = dynamic(() => import('@/workbench/tasks/tasks-tab'), { ssr: false });
const ProjectSettingsScreen = dynamic(() => import('@/components/project-settings-screen').then((m) => m.ProjectSettingsScreen), { ssr: false });
const SearchPanel = dynamic(() => import('@/workbench/search-panel').then((m) => m.SearchPanel), { ssr: false });
const FileSearchPanel = dynamic(() => import('@/workbench/file-search').then((m) => m.FileSearchPanel), { ssr: false });

/**
 * The three project tabs on a phone.
 *
 * The tab bar is shared: after Chat, Tasks and Files come whatever tools the
 * open tab hands it. At 390px the three
 * words were the first thing to spend that row and the tools were what got
 * pushed off it, so below `sm` each tab is its icon alone — the word is still
 * there for a screen reader, as `aria-label` on the tab itself.
 *
 * `min-w-11` is the 44px floor for a target a thumb has to hit: an icon in the
 * shared `px-3` comes to 40px on its own, which is under it. Above `sm` the
 * floor is dropped again so the tabs are sized by their words, exactly as they
 * always were.
 */
const TAB = 'gap-2 min-w-11 sm:min-w-0';
const GLYPH = 'size-4 shrink-0 sm:hidden';
const WORD = 'hidden sm:inline';

function LoadingFallback() {
  return (
    <div className="flex items-center justify-center h-screen">
      <div className="text-muted-foreground">Loading...</div>
    </div>
  );
}

function ProjectTabs() {
  const params = useSearchParams();
  const router = useRouter();
  const { confirmClose } = useConfirmDiscard();
  // The address decides which tab is showing and which chat is drawn in it, so
  // both survive a link, a fresh tab and the Back button
  // (docs/designs/app-shell.md §1.7).
  const { id: projectId, tab: addressTab, chat: openChat, file: openFile, line: openLine, task: openTask, view: tasksView, grid: openGrid, cell: openCell, settings: openSettings, ptab, pitem, connector, find, retired } = whereFrom(params);
  const { project, error: projectError, refetch } = useProject(projectId);
  // Where the user turned tasks off there is no Tasks tab, and an address
  // that names it opens the chat.
  const tasksOn = useTasksOn(projectId);
  const shownTab = addressTab === 'tasks' && !tasksOn ? 'chat' : addressTab;
  // The folder this screen is showing, which is where a shell opened from
  // its bar starts.
  useShowingFolder(projectDir(project));
  const { theme } = useTheme();
  const terminal = theme.headerVariant === 'terminal';
  // The chat is its own download so the other tabs draw without it; once the
  // screen has nothing else to do it is fetched ahead, and switching to it
  // does not wait on the network. It waits until the page's own reads are
  // well past (bw-fbzd.9).
  useEffect(() => {
    const idle = window.requestIdleCallback ?? ((ahead: () => void) => window.setTimeout(ahead, 0));
    const cancel = window.cancelIdleCallback ?? window.clearTimeout;
    let ask: number | undefined;
    const later = window.setTimeout(() => { ask = idle(() => { void loadChatTab(); }); }, PRELOAD_AFTER_MS);
    return () => {
      window.clearTimeout(later);
      if (ask !== undefined) cancel(ask);
    };
  }, []);

  // The board has been removed; tasks took its place. An old bookmark that names the
  // board or one of its cards lands on the Tasks tab, and the address is
  // cleaned so refresh and Back do not carry the retired parts around.
  useEffect(() => {
    if (retired) router.replace(addressWith(params, { tab: 'tasks' }));
  }, [retired, router, params]);

  // An address of a settings page that has moved becomes the current one.
  useEffect(() => {
    const moved = movedAddress('project', params);
    if (moved && openSettings) router.replace(`/project?${moved}`);
  }, [openSettings, router, params]);

  /** A move they made manually: it belongs in the history, so Back undoes it. */
  const go = useCallback(
    (patch: Parameters<typeof addressWith>[1]) => router.push(addressWith(params, patch)),
    [router, params],
  );

  // The settings are pushed one entry per section and tab, so the arrow that
  // closes them has to step over every entry this visit added; a pasted
  // address added none and is simply left for the project (bw-2t1c.10).
  const settingsPushes = useRef(0);
  useEffect(() => {
    if (!openSettings) settingsPushes.current = 0;
  }, [openSettings]);
  const goSettings = useCallback(
    (patch: Parameters<typeof addressWith>[1]) => {
      settingsPushes.current += 1;
      go(patch);
    },
    [go],
  );
  // Ctrl+K, or Cmd+K, opens the showing tab's search from anywhere on the
  // screen — but a terminal keeps the keys its shell is owed. A tab's own
  // controls open the same search (src/search/opener.tsx).
  const [searching, setSearching] = useState(false);
  const openSearch = useCallback(() => setSearching(true), []);
  const closeSearch = useCallback(() => setSearching(false), []);
  useEffect(() => {
    // The settings, while they are open, have a search of their own on this key.
    if (openSettings) return;
    const pressed = (event: KeyboardEvent) => {
      if (event.key.toLowerCase() !== 'k' || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return;
      if (event.target instanceof Element && event.target.closest('.xterm')) return;
      event.preventDefault();
      setSearching((was) => !was);
    };
    window.addEventListener('keydown', pressed);
    return () => window.removeEventListener('keydown', pressed);
  }, [openSettings]);

  const screen = (
    <Shell
      activeTab={shownTab}
      // The chat's own controls sit in this bar.
      toolbar
      barClassName={terminal ? 'terminal-header' : undefined}
      bar={
        <>
          <BackLink href="/" />
          {/* The way out that is always the same one. The arrow beside it is
              where the user came from, which is a different question and by
              now a different answer, so the project list has a control of its
              own rather than being whatever the history happens to hold
              (bw-430t). Nothing is intercepted here: it is the plain link it
              looks like, at any depth. */}
          <Button
            variant="ghost"
            size="icon"
            data-reach="band"
            className="shrink-0 text-t-tertiary hover:bg-surface-overlay hover:text-t-primary"
            asChild
          >
            <Link href="/" data-testid="home-button">
              <Home className="h-4 w-4 opacity-100" />
              <span className="sr-only">All projects</span>
            </Link>
          </Button>
          {/* The name is also the way to another project (bw-r8dg.2), and
              still the heading this screen is named by, with the control
              inside it.

              Ten pixels before it on top of the bar's own eight: the name is
              a WORD and the house before it is an icon carrying ten pixels
              of its own padding, so this is what makes the gap before the name
              the same as the gap between two icons — twenty-eight from one
              drawn thing to the next (bw-r8dg.1). None after it: the dots are
              the name's own menu, and the full twenty-eight set them as far
              from their arrow as the house is from the back arrow, which read
              as a stray button on a phone (bw-weih.10). Eight between the two
              icons and no less: their invisible thumb bands are 44px around
              a 36px paint, so anything tighter has one band reaching over its
              neighbour's middle.

              A flex box so the switcher inside gives way with it: as a block
              it kept the name's full width and ran over the dots. */}
          {(project || projectError) && (
            <>
              <h1 className="ml-2.5 flex min-w-0">
                <ProjectSwitcher
                  projectId={projectId}
                  name={`${project?.name ?? ''}${terminal ? '_' : ''}`}
                  // The neo-brutalist theme spells a project's name its own way;
                  // the bar it sits in is the same bar.
                  nameClassName={
                    terminal
                      ? 'font-mono text-lg font-bold uppercase tracking-wide'
                      : 'text-lg font-semibold'
                  }
                />
              </h1>
              <Button
                variant="ghost"
                size="icon"
                data-reach="band"
                // The same box as the arrow and the house. It used to be drawn
                // smaller than both, which gave it less padding than them and so a
                // different gap on either side of it (bw-r8dg.1).
                className="shrink-0 text-t-tertiary hover:bg-surface-overlay hover:text-t-primary"
                aria-label="Project settings"
                data-testid="project-menu"
                // The list, not the first section: on a phone the list is the
                // screen settings open on, and a wide screen shows the first
                // section beside it anyway.
                onClick={() => goSettings({ settings: 'list', ptab: null, pitem: null, connector: null, find: null })}
              >
                <EllipsisVertical className="h-4 w-4 opacity-100" />
              </Button>
            </>
          )}
          <WorkbenchStatus />
        </>
      }
      tabs={
        <Tabs
          value={shownTab}
          // Pushed, so the tab they left is a step back. It also keeps the chat or
          // chat it was pointed at: coming back to a tab should be what they were
          // reading, not an empty one.
          onValueChange={(next) =>
            go({ tab: next === 'chat' || next === 'files' ? next : 'tasks' })
          }
        >
          <TabsList data-testid="project-tabs">
            <TabsTrigger value="chat" data-testid="tab-chat" aria-label="Chat" className={TAB}>
              <MessageSquare className={GLYPH} aria-hidden="true" />
              <span className={WORD}>Chat</span>
            </TabsTrigger>
            {/* Tasks belong to the app, so every project has them unless the
                owner disabled them (docs/tasks.md). */}
            {tasksOn && (
              <TabsTrigger value="tasks" data-testid="tab-tasks" aria-label="Tasks" className={TAB}>
                <ListTodo className={GLYPH} aria-hidden="true" />
                <span className={WORD}>Tasks</span>
                {projectId && <TasksTabCount projectId={projectId} />}
              </TabsTrigger>
            )}
            <TabsTrigger value="files" data-testid="tab-files" aria-label="Files" className={TAB}>
              <Folder className={GLYPH} aria-hidden="true" />
              <span className={WORD}>Files</span>
            </TabsTrigger>
          </TabsList>
        </Tabs>
      }
    >
      {/* The project itself could not be loaded, so nothing under the tabs has
          anything to draw: every one of them is mounted only once the project
          is in hand. Without this the body was simply empty — the tabs sitting
          over nothing, with no word about why and no way to ask again, which is
          the same dead end as a spinner that never stops (bw-zkh4). */}
      {projectError && !project && (
        <div className="flex min-h-0 flex-1 items-center justify-center p-6">
          <ReadFailed
            data-testid="project-error"
            what="Couldn’t load project."
            why={projectError.message}
            onRetry={() => void refetch()}
          >
            <Button variant="ghost" size="sm" asChild>
              <Link href="/">All projects</Link>
            </Button>
          </ReadFailed>
        </div>
      )}

      {shownTab === 'chat' && !projectError && (
        <ChatTab projectId={projectId} projectPath={project?.path ?? null} openSessionId={openChat} />
      )}

      {shownTab === 'tasks' && !projectError && projectId && (
        <TasksTab
          projectId={projectId}
          projectPath={project?.path ?? null}
          // The open task is the address's, so a link, a reload and Back all
          // show the same one; picking another rewrites the address in place.
          selected={openTask}
          onSelect={(task) => showTask(params, task)}
          onOpenChat={(chat) => go({ tab: 'chat', chat })}
          onNewChat={() => go({ tab: 'chat', newchat: 'task' })}
          // The Grids view, its grid and its open cell are the address's too.
          view={tasksView}
          onView={(view) => showGrids(params, { view })}
          grid={openGrid}
          cell={openCell}
          onShowGrid={(where) => showGrids(params, where)}
          onOpenTask={(task) => go({ view: null, grid: null, cell: null, task })}
        />
      )}

      {/* Only the tab in front is mounted here too: a tree left alive behind the
          chat keeps watching a folder nobody is looking at. */}
      {shownTab === 'files' && !projectError && (
        <FilesTab
          projectId={projectId}
          projectPath={project?.path ?? null}
          file={openFile}
          line={openLine}
        />
      )}

      {project && openSettings && (
        // The library window, not a box drawn over the page: the tab behind it
        // cannot be reached while it is open, focus moves in on open and back on
        // close. It has no `onClose` — the way out is the bar's own arrow, which
        // steps the address back, so Escape leaves it where it is, as it did.
        <Overlay label={`${project.name} settings`} testId="project-settings" className="block p-0 sm:p-0">
          <ProjectSettingsScreen
            projectId={project.id}
            projectName={project.name}
            projectPath={project.path}
            projectLocalPath={project.localPath}
            archivedAt={project.archivedAt ?? undefined}
            section={openSettings === 'list' ? null : openSettings}
            tab={ptab}
            item={pitem}
            find={find}
            onOpen={(id) => goSettings({ settings: id ?? 'list', ptab: null, pitem: null, connector: null, find: null })}
            onHit={(hit) => goSettings({ settings: hit.page, ptab: hit.tab ?? null, pitem: null, connector: null, find: hit.find ?? null })}
            onTab={(id, item) => confirmClose(() => goSettings({ ptab: id, pitem: item ?? null, connector: null, find: null }))}
            onItem={(item) => goSettings({ pitem: item, find: null })}
            connector={connector}
            onConnector={(id) => goSettings({ connector: id, find: null })}
            backHref={addressWith(params, { settings: null, ptab: null, pitem: null, connector: null, find: null })}
            backSteps={() => stepsOut((url) => !url.searchParams.has('settings'), settingsPushes.current)}
            onUpdated={refetch}
            onGone={(how) => {
              if (how === 'deleted') forgetUnsaved();
              router.push('/');
            }}
          />
        </Overlay>
      )}
    </Shell>
  );

  // Every file path anywhere under here has to know whether it lives in this
  // project or one of its worktrees, because that is what decides whether it
  // opens in the Files tab or leaves for the desktop (bw-g3o3.9). It is read
  // once, here, rather than by each of the hundreds of chips that ask.
  return (
    <SearchOpener value={openSearch}>
      <PathsOpenProvider projectPath={projectDir(project)}>
        {screen}
        {searching &&
          (shownTab === 'files' && project ? (
            <FileSearchPanel projectId={projectId} projectPath={project.path} onClose={closeSearch} />
          ) : (
            <SearchPanel projectId={projectId} projectPath={project?.path ?? null} onClose={closeSearch} />
          ))}
      </PathsOpenProvider>
    </SearchOpener>
  );
}

export default function ProjectPage() {
  return (
    <Suspense fallback={<LoadingFallback />}>
      <ProjectTabs />
    </Suspense>
  );
}
