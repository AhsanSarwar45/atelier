/**
 * One search box, for whatever is being searched (bw-21a2.6).
 *
 * The box is the query: `title:loader -draft after:7d`. The controls under it
 * write those same words, and are drawn from them, so the user can type,
 * click, or both. A source — the chats, the board, the files — says what its
 * keys are, finds a page of matches and draws each with the places in it that
 * matched (source.ts); this draws the box, the controls, the list and the keys
 * that move through it. A switch beside the box hands the search to an agent
 * asked in plain words instead (ask.tsx). Its box takes the same keys and the
 * same controls, and the agent is restricted to them; switching carries them across.
 * The controls say every key there is a control for, so the empty box offers
 * only what none of them writes.
 */
'use client';

import { Fragment, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { ArrowDownUp, ChevronDown, Search as SearchIcon, Sparkles, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Overlay, overlayPanel } from '@/components/ui/overlay';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Row } from '@/components/ui/row';
import { Separator } from '@/components/ui/separator';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { animateAction, cancelOverlay, motionDuration, slideSelection } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { Ask } from '@/search/ask';
import { QueryBox } from '@/search/parts';
import type { Choice, Found, Page, Place, SearchSource, Segment, Tip } from '@/search/source';
import { carried, controlsOf, suggestionsFor, taking, withFilter, withScopes } from '@/search/syntax';

/** Words with the matched ones marked. */
/** What every source's box understands, whatever its keys. */
const WORD_TIPS: Tip[] = [
  { example: '"exact words"', meaning: 'Exact phrase' },
  { example: '-word', meaning: 'Leave out' },
];

/**
 * A row of controls: on a phone one line that scrolls sideways, so the results
 * keep the screen, fading at its end so it shows there is more; on a desktop
 * a line that wraps.
 */
const STRIP =
  '-mx-3 mt-2 flex items-center gap-1 overflow-x-auto px-3 [mask-image:linear-gradient(to_right,black_85%,transparent)] ' +
  'sm:mx-0 sm:flex-wrap sm:overflow-visible sm:px-0 sm:[mask-image:none]';

export function Marked({ segments }: { segments: Segment[] }) {
  return (
    <>
      {segments.map((segment, i) =>
        segment.mark ? (
          <mark key={i} data-testid="search-mark" className="rounded bg-amber-400/30 px-0.5 text-foreground">
            {segment.text}
          </mark>
        ) : (
          <span key={i}>{segment.text}</span>
        ),
      )}
    </>
  );
}

function FilterMenu({
  label,
  value,
  choices,
  testId,
  any = true,
  icon,
  onChange,
}: {
  label: string;
  value: string | null;
  choices: Choice[];
  testId: string;
  /** Whether "Any" is a choice; an order always has one. */
  any?: boolean;
  icon?: ReactNode;
  onChange: (value: string | null) => void;
}) {
  const [open, setOpen] = useState(false);
  const written = value?.toLowerCase();
  const chosen = choices.find((c) => [c.value, ...(c.also ?? [])].some((word) => word.toLowerCase() === written));
  const shown = value ? (chosen?.label ?? value) : label;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          size="xs"
          variant={value && any ? 'secondary' : 'ghost'}
          data-testid={testId}
          data-value={value ?? undefined}
          aria-label={any ? undefined : `${label}: ${shown}`}
          className="shrink-0 gap-1"
        >
          {icon}
          <span className="max-w-32 truncate">{shown}</span>
          <ChevronDown className="h-3 w-3" aria-hidden="true" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="max-h-72 w-48 overflow-y-auto p-1">
        {any && (
          <Row
            inset="md"
            radius="md"
            selected={!value}
            data-testid={`${testId}-any`}
            onClick={() => {
              onChange(null);
              setOpen(false);
            }}
          >
            <span className="text-sm">Any</span>
          </Row>
        )}
        {choices.map((choice) => (
          <Row
            key={choice.value}
            inset="md"
            radius="md"
            selected={choice === chosen}
            data-testid={`${testId}-choice`}
            data-value={choice.value}
            onClick={() => {
              onChange(choice.value);
              setOpen(false);
            }}
          >
            <span className="truncate text-sm">{choice.label}</span>
          </Row>
        ))}
      </PopoverContent>
    </Popover>
  );
}

export function Search<Item, Thing extends Found = Found>({
  source,
  onClose,
}: {
  source: SearchSource<Item, Thing>;
  onClose: () => void;
}) {
  const { words } = source;
  const [q, setQ] = useState(words.seed ?? '');
  const [sort, setSort] = useState(words.sorts[0]?.value ?? '');
  const [page, setPage] = useState<Page<Item> | null>(null);
  const [searched, setSearched] = useState(false);
  const [active, setActive] = useState(0);
  const [mode, setMode] = useState<'words' | 'ai'>('words');
  // The question for the AI: its own box, with the same keys as this one.
  const [question, setQuestion] = useState('');
  const box = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const previousHeight = useRef<number>();
  const resize = useRef<Animation>();
  const asked = useRef(0);
  // The latest way to find, without a new search each time a source redraws.
  const find = useRef(words.find);
  useEffect(() => {
    find.current = words.find;
  }, [words.find]);

  const look = (typed: string, order: string, cursor: number) => {
    const mine = ++asked.current;
    return find
      .current(typed, order, cursor)
      .catch((): Page<Item> => ({ items: [], next: null }))
      .then((found) => {
        if (mine !== asked.current) return;
        previousHeight.current = list.current?.offsetHeight;
        setPage((had) => (cursor && had ? { ...found, items: [...had.items, ...found.items] } : found));
        setSearched(true);
        if (!cursor) setActive(0);
      });
  };

  useLayoutEffect(() => {
    // Invalidate in-flight results before the next debounce starts.
    asked.current += 1;
    setSearched(false);
    if (!q.trim()) {
      if (page) previousHeight.current = list.current?.offsetHeight;
      setPage(null);
      return;
    }
    // A pause, so a search does not run on every keystroke.
    const wait = setTimeout(() => void look(q, sort, 0), 200);
    return () => clearTimeout(wait);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [q, sort]);

  const scopeKeys = useMemo(() => words.scopes.map((s) => s.value), [words.scopes]);
  const filterKeys = useMemo(() => words.filters.map((f) => f.key), [words.filters]);
  // Whichever box is shown is the one the controls read and write.
  const text = mode === 'ai' ? question : q;
  const setText = mode === 'ai' ? setQuestion : setQ;
  const controls = useMemo(
    () => controlsOf(text, words.grammar, scopeKeys, filterKeys),
    [text, words.grammar, scopeKeys, filterKeys],
  );
  const suggestions = useMemo(() => suggestionsFor(text, words.grammar), [text, words.grammar]);

  // Keep the last list in place while typing. Neither a pointer nor Enter
  // should be able to open a result from the previous query.
  const pending = Boolean(q.trim()) && !searched;
  const groups = useMemo(() => page ? words.groups(page.items) : [], [words, page]);
  const choices = useMemo<Place[]>(() => pending ? [] : groups.flatMap((group) => [group.head, ...group.places]), [groups, pending]);
  useLayoutEffect(() => {
    if (list.current) list.current.inert = pending;
  }, [pending, mode]);

  useLayoutEffect(() => {
    const node = list.current;
    const from = previousHeight.current;
    previousHeight.current = undefined;
    if (!node || !from) return;
    resize.current?.cancel();
    const to = node.offsetHeight;
    if (from !== to) resize.current = animateAction(node, 'search-height', [
      { height: from + 'px' }, { height: to + 'px' },
    ], motionDuration.feedback);
  }, [page]);

  useEffect(() => {
    list.current?.querySelector(`[data-choice="${active}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [active]);

  const change = (changed: string) => {
    setText(changed);
    box.current?.focus();
  };

  /** Tab takes the first suggestion, in either box. */
  const tabbed = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Tab' || event.shiftKey || !suggestions) return false;
    event.preventDefault();
    setText(taking(text, suggestions, suggestions.items[0]!));
    return true;
  };

  const switchTo = (next: 'words' | 'ai') => {
    if (next === mode) return;
    if (next === 'ai') setQuestion(carried(q, question, words.grammar));
    else setQ(carried(question, q, words.grammar));
    setMode(next);
  };

  const open = (place: Place) => {
    onClose();
    place.open();
  };

  const advance = (next: number) => {
    if (next === active) return;
    const item = (i: number) => list.current?.querySelector<HTMLElement>(`[data-choice="${i}"]`) ?? null;
    slideSelection(list.current, item(active), item(next), 'search-result');
    setActive(next);
  };

  const keyed = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown' && choices.length) {
      event.preventDefault();
      advance(Math.min(choices.length - 1, active + 1));
    } else if (event.key === 'ArrowUp' && choices.length) {
      event.preventDefault();
      advance(Math.max(0, active - 1));
    } else if (event.key === 'Enter' && choices[active]) {
      event.preventDefault();
      open(choices[active]!);
    } else {
      tabbed(event);
    }
  };

  const toggleScope = (scope: string) => {
    const now = controls.scopes.includes(scope)
      ? controls.scopes.filter((s) => s !== scope)
      : [...controls.scopes, scope];
    change(withScopes(text, words.grammar, now));
  };

  // One switch between the two ways of looking; a search in words is typed and
  // answered as you go, a question for the AI is asked with Enter. On a phone
  // it takes a line of its own under the box, so the box keeps its width.
  const modes = (
    <Tabs
      value={mode}
      onValueChange={(value) => switchTo(value === 'ai' ? 'ai' : 'words')}
      className="order-last basis-full sm:order-none sm:basis-auto"
    >
      <TabsList aria-label="Search mode" className="w-full sm:h-8 sm:w-auto">
        {(
          [
            { value: 'words', label: 'Search', icon: <SearchIcon className="h-3.5 w-3.5" aria-hidden="true" /> },
            { value: 'ai', label: 'Ask AI', icon: <Sparkles className="h-3.5 w-3.5" aria-hidden="true" /> },
          ] as const
        ).map((choice) => (
          <TabsTrigger
            key={choice.value}
            value={choice.value}
            data-testid={`search-mode-${choice.value}`}
            className="flex-1 gap-1.5 px-3 text-xs sm:h-6 sm:flex-none sm:px-2"
          >
            {choice.icon}
            {choice.label}
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  );
  const close = (
    <Button size="xs" variant="ghost" data-testid="search-close" aria-label="Close" className="shrink-0" onClick={onClose}>
      <X className="h-4 w-4" aria-hidden="true" />
    </Button>
  );

  // Under either box: what the word being typed could become, then the
  // controls. The AI orders what it finds itself, so it has no order to pick.
  const below = (
    <>
      {suggestions && (
        <div data-testid="search-suggestions" className={STRIP}>
          {suggestions.items.map((suggestion, i) => (
            <Button
              key={suggestion.insert}
              size="xs"
              variant="outline"
              data-testid="search-suggestion"
              className="shrink-0 font-mono"
              onClick={() => change(taking(text, suggestions, suggestion))}
            >
              {suggestion.label}
              {i === 0 && <kbd className="ml-1 hidden text-[10px] text-muted-foreground sm:inline">Tab</kbd>}
            </Button>
          ))}
        </div>
      )}

      <div data-testid="search-controls" className={STRIP}>
        {words.scopes.length > 0 && (
          <div role="group" aria-label="Look in" className="flex shrink-0 items-center gap-0.5">
            {words.scopes.map((scope) => {
              const on = controls.scopes.includes(scope.value);
              return (
                <Button
                  key={scope.value}
                  size="xs"
                  variant={on ? 'secondary' : 'ghost'}
                  aria-pressed={on}
                  data-testid={`search-scope-${scope.value}`}
                  className="shrink-0"
                  onClick={() => toggleScope(scope.value)}
                >
                  {scope.label}
                </Button>
              );
            })}
          </div>
        )}
        {words.scopes.length > 0 && words.filters.length > 0 && (
          <Separator orientation="vertical" className="mx-1 h-4" aria-hidden="true" />
        )}
        {words.filters.map((filter) => (
          <FilterMenu
            key={filter.key}
            label={filter.label}
            value={controls.filters[filter.key] ?? null}
            choices={filter.choices}
            testId={`search-filter-${filter.key}`}
            onChange={(value) => change(withFilter(text, words.grammar, filter.key, value))}
          />
        ))}
        {mode === 'words' && words.sorts.length > 1 && (
          <div className="ml-auto shrink-0">
            <FilterMenu
              label="Order"
              value={sort}
              choices={words.sorts}
              testId="search-sort"
              any={false}
              icon={<ArrowDownUp className="h-3 w-3" aria-hidden="true" />}
              onChange={(value) => value && setSort(value)}
            />
          </div>
        )}
      </div>
    </>
  );

  const row = (place: Place, index: number) => (
    <Row
      key={place.key}
      inset="lg"
      selected={active === index}
      data-choice={index}
      data-testid={place.testId}
      {...place.attrs}
      onMouseMove={() => {
        if (index !== active && list.current) cancelOverlay(list.current);
        setActive(index);
      }}
      onClick={() => open(place)}
      className={`relative ${place.className ?? ''}`}
    >
      {place.body}
    </Row>
  );

  let index = -1;
  return (
    <Overlay testId="search-panel" label={words.label} onClose={onClose}>
      <div className={cn(overlayPanel, 'max-w-4xl')}>
        {mode === 'ai' ? (
          <Ask
            ref={box}
            source={source.ask}
            grammar={words.grammar}
            question={question}
            onQuestion={setQuestion}
            onKey={tabbed}
            below={below}
            onClose={onClose}
            aside={
              <>
                {modes}
                {close}
              </>
            }
          />
        ) : (
          <>
            <div className="border-b border-border/60 p-3">
              <div className="flex flex-wrap items-center gap-2">
                {/* eslint-disable-next-line jsx-a11y/no-autofocus */}
                <QueryBox
                  ref={box}
                  autoFocus
                  icon={<SearchIcon aria-hidden="true" />}
                  data-testid="search-input"
                  value={q}
                  onChange={(e) => setQ(e.target.value)}
                  onKeyDown={keyed}
                  placeholder={words.placeholder}
                  aria-label={words.label}
                  spellCheck={false}
                  className={cn(q && 'font-mono')}
                />
                {modes}
                {close}
              </div>

              {below}
            </div>

            {/* On a phone the panel is the screen, so the results take whatever
                is left under the box you type in. On a desktop it stays the
                content-sized card it was. */}
            <div
              ref={list}
              data-testid="search-results"
              aria-busy={pending}
              className="min-h-0 flex-1 overflow-y-auto transition-opacity aria-busy:opacity-50 sm:max-h-[60vh] sm:flex-none"
            >
              {!page && (
                <dl data-testid="search-tips" className="grid grid-cols-[auto_1fr] items-baseline gap-x-4 gap-y-1.5 px-4 py-3 text-xs">
                  {[...WORD_TIPS, ...words.tips].map((tip) => (
                    <Fragment key={tip.example}>
                      <dt className="font-mono text-foreground/90">{tip.example}</dt>
                      <dd className="text-muted-foreground">{tip.meaning}</dd>
                    </Fragment>
                  ))}
                </dl>
              )}

              {groups.map((group) => (
                <div key={group.key} data-testid={group.testId} {...group.attrs} className="border-b border-border/40 py-1 last:border-b-0">
                  {row(group.head, ++index)}
                  {group.places.map((place) => row(place, ++index))}
                </div>
              ))}

              {page && page.next !== null && (
                <div className="p-2 text-center">
                  <Button size="xs" variant="ghost" data-testid="search-more" onClick={() => void look(q, sort, page.next!)}>
                    More
                  </Button>
                </div>
              )}
              {page && !page.items.length && (
                <p data-testid="search-nothing" className="px-4 py-6 text-sm text-muted-foreground">
                  {words.nothing}
                </p>
              )}
            </div>
          </>
        )}
      </div>
    </Overlay>
  );
}
