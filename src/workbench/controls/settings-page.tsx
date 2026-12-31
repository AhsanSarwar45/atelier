/**
 * A settings page in the chat: the one its address opens, drawn by the same
 * code as the settings screens (app-page.tsx, project-page.tsx), so it shows
 * and does what it does there. The address is the control's own and never the
 * browser's: a tab opened in the chat leaves the chat where it is.
 */
'use client';

import { useContext, useLayoutEffect, useRef, useState, type FocusEvent, type ReactNode, type RefObject } from 'react';


import { useAppPage } from '@/components/settings/app-page';
import { useProjectPage, type ProjectPageProps } from '@/components/settings/project-page';
import { changedAddress, movedAddress } from '@/components/settings/settings-map';
import type { SettingsContents } from '@/components/settings/settings-screen';
import { findLabel } from '@/components/settings/settings-search';
import { UnsavedChanges, useConfirmDiscard } from '@/components/settings/unsaved-changes';
import { Button } from '@/components/ui/button';
import { ReadFailed } from '@/components/ui/read-failed';
import { useProject, type ProjectWithTags } from '@/hooks/use-project';
import { useRouter } from '@/hooks/use-router';
import { forgetUnsaved } from '@/lib/unsaved';
import { cn } from '@/lib/utils';
import { ChatPlaceContext } from '@/workbench/chat-place';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import { WidgetHeading } from '@/workbench/widget-heading';

const loading = <p className="text-sm text-t-tertiary">Loading…</p>;

/**
 * Hides the rest of the page around the setting `find` names, once the page
 * has drawn it. What stays is its group, or the groups that say they belong
 * together (`data-settings-part`).
 */
function useOnlySetting(body: RefObject<HTMLElement>, find: string | null | undefined) {
  useLayoutEffect(() => {
    const root = body.current;
    if (!root || !find) return;
    const narrow = () => {
      const label = findLabel(root, find);
      let kept = label?.closest<HTMLElement>('[data-settings-part]') ?? label?.closest<HTMLElement>('section');
      if (kept?.lastElementChild instanceof HTMLElement) kept.lastElementChild.style.marginBottom = '0';
      for (; kept && kept !== root; kept = kept.parentElement) {
        kept.style.marginBottom = '0';
        for (const beside of kept.parentElement?.children ?? []) {
          if (beside !== kept && beside instanceof HTMLElement) beside.style.display = 'none';
        }
      }
    };
    const drawn = new MutationObserver(narrow);
    drawn.observe(root, { childList: true, subtree: true });
    narrow();
    return () => drawn.disconnect();
  }, [body, find]);
}

/** Its height in the chat before the rest is behind Show all: `max-h-[32rem]`, and some to spare. */
const CUT_AT = 32 * 16 + 96;

/** A page cut short while it is much taller than its place in the chat. */
function Cut({ children, body, find }: { children: ReactNode; body: RefObject<HTMLElement>; find?: string | null }) {
  const inner = useRef<HTMLDivElement>(null);
  const [tall, setTall] = useState(false);
  const [all, setAll] = useState(false);
  useOnlySetting(body, find);
  useLayoutEffect(() => {
    const page = inner.current;
    if (!page) return;
    const measure = () => setTall(page.scrollHeight > CUT_AT);
    measure();
    const measured = new ResizeObserver(measure);
    measured.observe(page);
    return () => measured.disconnect();
  }, [find]);
  const cut = tall && !all;
  // Tab can reach a field below the cut.
  const reached = (event: FocusEvent<HTMLDivElement>) => {
    if (cut && inner.current?.contains(event.target) && event.target.getBoundingClientRect().bottom > event.currentTarget.getBoundingClientRect().bottom) setAll(true);
  };
  return (
    <div className={cn('relative', cut && 'max-h-[32rem] overflow-hidden')} onFocus={reached}>
      <div ref={inner}>{children}</div>
      {cut && (
        <div className="pointer-events-none absolute inset-x-0 bottom-0 flex justify-center bg-gradient-to-t from-surface-base to-transparent pt-20">
          <Button variant="outline" size="sm" className="pointer-events-auto bg-surface-base max-md:min-h-11" onClick={() => setAll(true)}>
            Show all
          </Button>
        </div>
      )}
    </div>
  );
}

/** `project` is the name of the project whose settings they are. */
function Page({ project, sections, section, find, waiting, save, children }: SettingsContents & { project?: string }) {
  const body = useRef<HTMLDivElement>(null);
  if (waiting) return loading;
  const page = section ? sections.find((one) => one.id === section) : sections[0];
  if (!page) return <p className="text-sm text-t-tertiary">Page not found</p>;
  return (
    <>
      <Cut body={body} find={find}>
        {/* One setting has its own group's heading. */}
        {!find && <WidgetHeading title={project ? `${project} · ${page.label}` : page.label} />}
        {/* The last group's bottom margin is for a page; here the link follows. */}
        <div ref={body} data-testid="settings-page" className="min-w-0 [&>:last-child>:last-child>section:last-child]:mb-0 [&>:last-child>section:last-child]:mb-0 [&>section:last-child]:mb-0">
          {children}
        </div>
      </Cut>
      {save && <div className="flex">{save}</div>}
    </>
  );
}

interface At {
  at: URLSearchParams;
}

function AppPage({ at }: At) {
  const chat = useContext(ChatPlaceContext);
  const [here, setHere] = useState(() => {
    if (!chat || chat.profileId === SYSTEM_PROFILE || at.has('account')) return at;
    // The page of the chat's provider opens at the account the chat runs on.
    const page = at.get('section');
    return page === chat.provider ? changedAddress(at, { account: chat.profileId }) : at;
  });
  return <Page {...useAppPage(here, (changes) => setHere((was) => changedAddress(was, changes)))} />;
}

function OfProject({ at, project, onUpdated, onGone }: At & { project: ProjectWithTags } & Pick<ProjectPageProps, 'onUpdated' | 'onGone'>) {
  const { confirmClose } = useConfirmDiscard();
  const [here, setHere] = useState(at);
  const patch = (changes: Parameters<typeof changedAddress>[1]) => setHere((was) => changedAddress(was, changes));
  return (
    <Page
      project={project.name}
      {...useProjectPage({
        projectId: project.id,
        projectName: project.name,
        projectPath: project.path,
        projectLocalPath: project.localPath,
        archivedAt: project.archivedAt ?? undefined,
        section: here.get('settings'),
        tab: here.get('ptab'),
        find: here.get('find'),
        onTab: (ptab, item) => confirmClose(() => patch({ ptab, pitem: item, connector: null })),
        item: here.get('pitem'),
        onItem: (pitem) => patch({ pitem }),
        connector: here.get('connector'),
        onConnector: (connector) => patch({ connector }),
        onUpdated,
        onGone,
      })}
    />
  );
}

function ProjectPage({ at }: At) {
  const id = at.get('id');
  const { project, error, refetch } = useProject(id, { aside: true });
  const router = useRouter();
  const chat = useContext(ChatPlaceContext);
  const [deleted, setDeleted] = useState<string | null>(null);
  const gone: ProjectPageProps['onGone'] = (how) => {
    if (how !== 'deleted') void refetch();
    // The chat went with its project.
    else if (id === chat?.projectId) {
      forgetUnsaved();
      router.push('/');
    }
    else setDeleted(project?.name ?? '');
  };
  if (deleted !== null) return <p className="text-sm text-t-tertiary">{deleted} was deleted</p>;
  if (error) return <ReadFailed what="Couldn’t load the project." why={error.message} onRetry={() => void refetch()} />;
  return project ? <OfProject at={at} project={project} onUpdated={() => void refetch()} onGone={gone} /> : loading;
}

/** The settings page at `href`. */
export function SettingsPageControl({ href }: { href: string }) {
  const url = new URL(href, 'http://app');
  const ofProject = url.pathname === '/project';
  const at = movedAddress(ofProject ? 'project' : 'app', url.searchParams) ?? url.searchParams;
  return <UnsavedChanges key={href}>{ofProject ? <ProjectPage at={at} /> : <AppPage at={at} />}</UnsavedChanges>;
}
