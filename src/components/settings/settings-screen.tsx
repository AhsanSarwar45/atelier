/**
 * A screen made of pages: one bar, a menu of the pages under their group
 * headings, and the open page beside it.
 *
 * On a wide screen the menu stands in a column on the left and the page fills
 * the rest. On a phone there is no room for both, so the menu is the first
 * screen and a page opens over it, with its own way back — the same swap the
 * agent-files browser makes between its tree and its reader.
 *
 * The open page is the caller's to hold, because it belongs in the address:
 * `/settings?section=accounts` opens the same page a link to it would, and
 * Back steps out of it (docs/designs/app-shell.md §1.7). This component only
 * says which page was pressed.
 *
 * The search above the menu finds settings on every page. Its results stand
 * in place of the page, which stays mounted so an editor keeps its text.
 *
 * The settings screen and the project's settings are both drawn with it, so
 * the two agree on where the menu is, how a page is headed and how a phone
 * moves between them (bw-2t1c.2).
 */
'use client';

import { Fragment, startTransition, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { ChevronLeft, ChevronRight } from 'lucide-react';

import { BackLink } from '@/components/back-link';
import { PageActionsPlace } from '@/components/settings/page-actions';
import { RelatedLinks, type RelatedLink } from '@/components/settings/related-links';
import { SettingIcon } from '@/components/settings/setting-icon';
import type { SettingsHit, SettingsPageDef } from '@/components/settings/settings-map';
import { SettingsResults, SettingsSearchField, useFindSetting, useSettingsSearch } from '@/components/settings/settings-search';
import { UnsavedChangesDialog, useConfirmDiscard } from '@/components/settings/unsaved-changes';
import { ToolButton } from '@/components/shell';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { Row } from '@/components/ui/row';
import { Spinner } from '@/components/ui/spinner';
import { usePhoneScreen } from '@/lib/screen-width';
import { cn } from '@/lib/utils';
import { useWindowEdge } from '@/lib/window-edges';

function PageHeading({ page }: { page: SettingsPageDef }) {
  return (
    <h2 className="flex items-center gap-2.5 text-lg font-semibold text-t-primary">
      <SettingIcon name={page.label} icon={page.icon} className="[&>svg]:size-5" />
      {page.label}
    </h2>
  );
}

/** The pages of a settings screen, the one the address opens, and its contents. */
export interface SettingsContents {
  sections: readonly SettingsPageDef[];
  /** The page the address names; `null` is the menu itself, which only a phone draws on its own. */
  section: string | null;
  /** The open tab, so a setting is found again after a tab opens. */
  tab?: string | null;
  /** The text of the setting to scroll to on the open page. */
  find?: string | null;
  /** The address names a page that is not in the menu yet, because the menu is still being read. */
  waiting?: boolean;
  /** The menu itself is still being read. */
  loadingSections?: boolean;
  /** The open page fills the body instead of a reading column. */
  wide?: boolean;
  /** Links under the page's heading to the pages that affect the same thing. */
  related?: readonly RelatedLink[];
  /** The button that saves the open page, while there is something to save. */
  save?: ReactNode;
  /** The open page's contents. */
  children: ReactNode;
}

export function SettingsScreen({
  title,
  backHref,
  sections,
  section,
  tab = null,
  find = null,
  onOpen,
  onHit,
  children,
  save,
  related = [],
  backSteps,
  wide,
  waiting = false,
  loadingSections = false,
}: SettingsContents & {
  title: string;
  /** How many history entries the arrow steps over; see BackLink. */
  backSteps?: number | (() => number);
  /** Where the bar's arrow goes when nothing of ours is behind this screen. */
  backHref: string;
  /** The user pressed a page (or, on a phone, the way back to the menu: `null`). */
  onOpen: (id: string | null) => void;
  /** The user chose a search result. */
  onHit: (hit: SettingsHit) => void;
}) {
  const phone = usePhoneScreen();
  const { confirmLeave } = useConfirmDiscard();
  // A wide screen always shows a page: the first one, when the address names none.
  const shown = waiting ? null : (section ?? (phone ? null : (sections[0]?.id ?? null)));
  const open = sections.find((s) => s.id === shown) ?? null;
  const missing = !waiting && section !== null && !open;
  const page = Boolean(open) || waiting || missing;

  const body = useRef<HTMLElement>(null);
  const nav = useRef<HTMLElement>(null);
  const edge = useWindowEdge();
  /** Where the open page's own buttons go, beside its heading. */
  const [actions, setActions] = useState<HTMLElement | null>(null);
  const hit = (chosen: SettingsHit) =>
    confirmLeave(() => {
      // Keep the results visible until the destination is ready.
      startTransition(() => {
        search.setQuery('');
        onHit(chosen);
      });
    });
  const search = useSettingsSearch(sections, hit);
  const { searching } = search;
  const go = (id: string | null) =>
    confirmLeave(() => {
      startTransition(() => {
        search.setQuery('');
        onOpen(id);
      });
    });

  // The open page's row stays in view, and a page opens at its top.
  useLayoutEffect(() => {
    nav.current?.querySelector('[aria-current="page"]')?.scrollIntoView?.({ block: 'nearest' });
  }, [shown, loadingSections]);
  useLayoutEffect(() => {
    if (body.current) body.current.scrollTop = 0;
  }, [shown]);
  useFindSetting(body, searching ? null : find, `${shown} ${tab}`);

  const results = <SettingsResults search={search} onHit={hit} />;

  return (
    <div data-testid="settings-screen" className="flex h-dvh flex-col overflow-hidden bg-surface-base">
      <UnsavedChangesDialog />
      <div
        ref={edge}
        data-shell-bar
        data-testid="settings-bar"
        className="relative flex h-12 shrink-0 items-center gap-2 border-b border-border/40 bg-background/80 px-3"
      >
        {page && (
          <Button
            variant="outline"
            size="sm"
            className="sr-only [clip-path:inset(50%)] focus:not-sr-only focus:[clip-path:none] focus:absolute focus:left-3 focus:top-2 focus:z-10 focus:bg-background focus:px-3 focus:py-1.5"
            onClick={() => body.current?.focus()}
          >
            Skip to content
          </Button>
        )}
        {phone && page ? (
          <ToolButton
            size="md"
            icon={<ChevronLeft />}
            label="All settings"
            onClick={() => go(null)}
            data-testid="settings-sections"
          />
        ) : (
          <BackLink href={backHref} steps={backSteps} />
        )}
        <h1 className="truncate text-lg font-semibold text-t-primary">
          {phone && open ? open.label : title}
        </h1>
        {save && <div className="ml-auto flex shrink-0 items-center">{save}</div>}
      </div>
      <div className="flex min-h-0 flex-1">
        <nav
          ref={nav}
          aria-label={title}
          data-testid="settings-nav"
          className={cn(
            'w-full shrink-0 overflow-y-auto [scrollbar-gutter:stable] border-border/40 pb-[--mini-player] md:w-56 md:border-r',
            phone && page && 'hidden',
          )}
        >
          <div className="sticky top-0 z-10 bg-surface-base p-3 md:px-2 md:pb-1 md:pt-3">
            <SettingsSearchField search={search} />
          </div>
          {phone && searching ? (
            <div className="px-3 pb-4">{results}</div>
          ) : loadingSections ? (
            <Spinner className="m-4" label="Loading settings" />
          ) : (
            <ul className="pb-3 md:px-2">
              {sections.map((s, i) => (
                <Fragment key={s.id}>
                  {s.group !== sections[i - 1]?.group && (
                    <li className="px-4 pb-1 pt-4 text-xs font-medium text-t-muted md:px-3" data-testid="settings-group-heading">
                      {s.group}
                    </li>
                  )}
                  <li>
                    <Row
                      inset={phone ? 'lg' : 'sm'}
                      gap="lg"
                      radius={phone ? 'none' : 'md'}
                      ruled={phone}
                      selected={!phone && !searching && s.id === shown}
                      aria-current={s.id === shown ? 'page' : undefined}
                      data-testid={`settings-section-${s.id}`}
                      onClick={() => go(s.id)}
                      className={cn(!phone && 'px-3')}
                    >
                      <SettingIcon name={s.label} icon={s.icon} />
                      <span className="min-w-0 flex-1 truncate text-sm">{s.label}</span>
                      {phone && <ChevronRight className="size-4 shrink-0 text-t-muted" aria-hidden="true" />}
                    </Row>
                  </li>
                </Fragment>
              ))}
            </ul>
          )}
        </nav>
        <main
          ref={body}
          tabIndex={-1}
          data-testid="settings-body"
          className={cn('min-h-0 min-w-0 flex-1 overflow-y-auto md:[scrollbar-gutter:stable] pb-[--mini-player] focus:outline-none', phone && !page && 'hidden')}
        >
          {!phone && searching && <div className="mx-auto max-w-3xl p-4 sm:p-6">{results}</div>}
          {/* The one heading a page gets. A phone already names it in the
              bar, so there it is not drawn twice; a page never heads itself
              with its own name. */}
          <div hidden={!phone && searching}>
            {waiting && (
              <p className="flex items-center gap-2 p-6 text-sm text-t-tertiary">
                <Spinner /> Loading…
              </p>
            )}
            {missing && (
              <EmptyState title="Page not found" className="h-full">
                <Button variant="outline" size="sm" onClick={() => go(null)}>
                  All settings
                </Button>
              </EmptyState>
            )}
            {open && (
              <div className={cn('mx-auto p-4 sm:p-6', !wide && 'max-w-3xl')}>
                {(!phone || related.length > 0) && (
                  <div className="mb-5 flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
                    {!phone && <PageHeading page={open} />}
                    <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
                      <RelatedLinks links={related} />
                      {!phone && <div ref={setActions} className="flex items-center gap-2 empty:hidden" />}
                    </div>
                  </div>
                )}
                <PageActionsPlace.Provider value={actions}>{children}</PageActionsPlace.Provider>
              </div>
            )}
          </div>
        </main>
      </div>
    </div>
  );
}
