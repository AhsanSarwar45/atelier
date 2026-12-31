/**
 * The settings search: its field, which Ctrl+K or Cmd+K focuses, and the list
 * of settings it finds. Also the scroll to a setting once its page is open.
 */
'use client';

import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from 'react';

import { ChevronRight, Search } from 'lucide-react';

import { SettingIcon } from '@/components/settings/setting-icon';
import { searchSettings, type SettingsHit, type SettingsPageDef } from '@/components/settings/settings-map';
import { EmptyState } from '@/components/ui/empty-state';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { Row } from '@/components/ui/row';
import { motionAllowed } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';

const RESULTS = 'settings-results';
const optionId = (index: number) => `${RESULTS}-${index}`;

export interface SettingsSearch {
  query: string;
  setQuery: (query: string) => void;
  /** Whether the results stand in place of the open page. */
  searching: boolean;
  hits: SettingsHit[];
  active: number;
  setActive: (index: number) => void;
  field: RefObject<HTMLInputElement>;
  onKeyDown: (event: KeyboardEvent) => void;
}

/** The search over `pages`; `onHit` opens what the user chose. */
export function useSettingsSearch(pages: readonly SettingsPageDef[], onHit: (hit: SettingsHit) => void): SettingsSearch {
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const field = useRef<HTMLInputElement>(null);
  const hits = searchSettings(pages, query);
  const at = Math.min(active, Math.max(hits.length - 1, 0));

  useEffect(() => {
    const pressed = (event: globalThis.KeyboardEvent) => {
      if (event.key.toLowerCase() !== 'k' || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return;
      event.preventDefault();
      field.current?.focus();
      field.current?.select();
    };
    window.addEventListener('keydown', pressed);
    return () => window.removeEventListener('keydown', pressed);
  }, []);
  useEffect(() => {
    document.getElementById(optionId(at))?.scrollIntoView?.({ block: 'nearest' });
  }, [at]);

  return {
    query,
    setQuery: (next) => {
      setQuery(next);
      setActive(0);
    },
    searching: query.trim() !== '',
    hits,
    active: at,
    setActive,
    field,
    onKeyDown: (event) => {
      if (event.key === 'Escape' && query) {
        event.preventDefault();
        event.stopPropagation();
        setQuery('');
      } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        if (!hits.length) return;
        event.preventDefault();
        setActive((at + (event.key === 'ArrowDown' ? 1 : hits.length - 1)) % hits.length);
      } else if (event.key === 'Enter' && hits[at]) {
        event.preventDefault();
        onHit(hits[at]);
      }
    },
  };
}

export function SettingsSearchField({ search }: { search: SettingsSearch }) {
  const { query, setQuery, searching, hits, active, field, onKeyDown } = search;
  return (
    <Input
      ref={field}
      type="search"
      role="combobox"
      aria-label="Search settings"
      aria-expanded={searching}
      aria-controls={RESULTS}
      aria-activedescendant={searching && hits.length ? optionId(active) : undefined}
      aria-autocomplete="list"
      autoComplete="off"
      spellCheck={false}
      data-testid="settings-search"
      placeholder="Search settings"
      value={query}
      onChange={(event) => setQuery(event.target.value)}
      onKeyDown={onKeyDown}
      className="pr-14 [&::-webkit-search-cancel-button]:hidden"
      start={<Search aria-hidden="true" />}
      end={<kbd className="hidden pr-1.5 font-sans text-xs text-t-muted md:inline" aria-hidden="true">{searching ? 'Esc' : 'Ctrl K'}</kbd>}
    />
  );
}

/** The name with the words of the query marked. */
function MarkedName({ name, query }: { name: string; query: string }) {
  const wanted = query.trim().split(/\s+/).map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  return (
    <>
      {name.split(new RegExp(`(${wanted.join('|')})`, 'gi')).map((part, i) =>
        // A split on one group puts what matched at the odd places.
        i % 2 ? <mark key={i} className="rounded-sm bg-amber-400/30 text-inherit">{part}</mark> : part,
      )}
    </>
  );
}

export function SettingsResults({ search, onHit }: { search: SettingsSearch; onHit: (hit: SettingsHit) => void }) {
  const { query, hits, active, setActive } = search;
  return (
    <section aria-label="Search results" data-testid="settings-results">
      <h2 className="mb-4 truncate text-lg font-semibold text-t-primary">Results for “{query.trim()}”</h2>
      <p role="status" className="sr-only">{hits.length === 1 ? '1 result' : `${hits.length} results`}</p>
      {hits.length === 0 && <EmptyState title="No results" />}
      <Panel id={RESULTS} role="listbox" aria-label="Settings" tone="frame" inset="none" className={cn(hits.length === 0 ? 'hidden' : 'overflow-hidden')}>
        {hits.map((hit, index) => (
          <Row
            key={`${hit.page} ${hit.tab ?? ''} ${hit.find ?? ''}`}
            id={optionId(index)}
            role="option"
            tabIndex={-1}
            aria-selected={index === active}
            selected={index === active}
            ruled
            gap="lg"
            data-testid="settings-result"
            onMouseMove={() => index !== active && setActive(index)}
            onClick={() => onHit(hit)}
          >
            <SettingIcon name={hit.label} icon={hit.icon} />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-medium"><MarkedName name={hit.label} query={query} /></span>
              <span className="block truncate text-xs text-t-muted">{hit.trail.join(' › ')}</span>
            </span>
            <ChevronRight className="size-4 shrink-0 text-t-muted" aria-hidden="true" />
          </Row>
        ))}
      </Panel>
    </section>
  );
}

/** How long a page may take to draw the setting it was opened at. */
const FIND_MS = 5000;
/** How long the setting is kept in view while the rest of its page is still being drawn. */
const SETTLE_MS = 1000;
/** What the user does to look elsewhere. */
const MOVES = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;

/** The visible element whose own text is `label`. */
export function findLabel(root: HTMLElement, label: string): HTMLElement | null {
  const texts = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (texts.nextNode()) {
    const { textContent, parentElement } = texts.currentNode;
    if (textContent?.trim() !== label || !parentElement?.getClientRects().length) continue;
    if (!parentElement.closest('[data-testid="settings-results"], [role="tablist"], select, button')) return parentElement;
  }
  return null;
}

/** Scrolls to the setting `find` names once its page has drawn it, focuses it and highlights it briefly. */
export function useFindSetting(body: RefObject<HTMLElement>, find: string | null, place: string) {
  useLayoutEffect(() => {
    const root = body.current;
    if (!root || !find) return;
    let label: HTMLElement | null = null;
    let timer: number | undefined;
    const look = () => {
      if (label?.isConnected) {
        label.scrollIntoView({ block: 'center' });
        return;
      }
      const first = !label;
      label = findLabel(root, find);
      if (!label) return;
      label.scrollIntoView({ block: 'center' });
      if (!first) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(stop, SETTLE_MS);
      const target = label.closest<HTMLElement>('[data-setting], section') ?? label;
      target.tabIndex = -1;
      target.style.outline = 'none';
      target.focus({ preventScroll: true });
      if (motionAllowed()) target.animate?.([{ boxShadow: '0 0 0 2px hsl(var(--ring))' }, { boxShadow: '0 0 0 2px transparent' }], { duration: 2000, easing: 'ease-in' });
    };
    const drawn = new MutationObserver(look);
    const stop = () => {
      drawn.disconnect();
      window.clearTimeout(timer);
      for (const move of MOVES) window.removeEventListener(move, stop, true);
    };
    drawn.observe(root, { childList: true, subtree: true, characterData: true });
    for (const move of MOVES) window.addEventListener(move, stop, true);
    timer = window.setTimeout(stop, FIND_MS);
    look();
    return stop;
  }, [body, find, place]);
}
