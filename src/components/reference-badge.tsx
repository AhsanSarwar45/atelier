/**
 * One of Atelier's own things — a chat, a skill, a diff, a task, a grid — as the one
 * badge it is drawn as wherever it is named.
 *
 * A reference is written into the composer, sent, and read back in the
 * transcript, and the user must see the same badge at every step: the task's
 * number with its status colour, the chat's name beside its provider's mark, the
 * skill's name beside the skill mark (bw-mi3s.1). So there is one face here,
 * `ReferenceFace`, and two ways of wearing it:
 *
 * - `ReferenceBadge`, in a message: a control that opens what it names.
 * - `referenceBadgeElement`, in the composer: the same face rendered to DOM,
 *   because CodeMirror draws the message input and takes an element, not a tree.
 *   It is a drawing of text still being edited, so it opens nothing and lets the
 *   click through to place a caret — the same rule as a file badge there.
 *
 * Only the wrapper differs; the badge, its classes, its icon and its words are
 * built by the same code, so the two cannot drift.
 */
'use client';

import { useSearchParams } from 'next/navigation';


import { FileDiff, GitMerge, Grid2x2Plus, Grid3x3, ListChecks, ListPlus, MessageSquare, ScanSearch, Sparkles } from 'lucide-react';
import { renderToStaticMarkup } from 'react-dom/server';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import { useRouter } from '@/hooks/use-router';
import { addressWith, lineFrom } from '@/lib/address';
import { classesFor, type Tone } from '@/lib/state-styles';
import { cn } from '@/lib/utils';
import { parseGridId, type Chosen, type GridRef } from '@/workbench/grids/selection';
import { linkedNoun } from '@/workbench/item-links';
import type { Provider } from '@/workbench/protocol';
import { SentIcon } from '@/workbench/provider-icon';
import { onProviderList, providerInfo, providerList, useProvider, type ProviderInfo } from '@/workbench/providers';
import { chatParts, parseDiffId, type DiffReference } from '@/workbench/references';

/** What a badge needs to know to draw one reference. */
export type Reference =
  | {
      kind: 'chat';
      /** The chat's id, then `#` and an item's id when it names one item. */
      id: string;
      /** The item of the chat it names (`linkIdOf`), or none for the whole chat. */
      message?: string | null;
      /** The chat's name, or null while it is not known yet. */
      name: string | null;
      provider?: Provider;
      /** The project the chat is in, when it is known. */
      projectId?: string | null;
    }
  | {
      kind: 'skill';
      id: string;
      /** The skill's name in the library, or null to show its id. */
      name: string | null;
      description?: string;
    }
  | {
      kind: 'diff';
      /** What follows `@diff:`, as written. */
      id: string;
      /** What it says, or null for an id that names nothing. */
      diff: DiffReference | null;
      /** What happened to the file, when the `@` menu knew. */
      status?: string;
    }
  | {
      kind: 'task';
      /** The task's number in its project, or '' for a bare `@task`: a new one. */
      id: string;
      /** The task's title, or null while it is not known yet. */
      title?: string | null;
      /** The task's status (docs/tasks.md), when it is known. */
      status?: string;
    }
  | {
      /** A bare `@merge`: the user asking the agent to merge this branch. */
      kind: 'merge';
      id: '';
    }
  | {
      /** A coverage grid, or cells of it (docs/grids.md). */
      kind: 'grid';
      /** What follows `@grid:`, as written. */
      id: string;
      /** The grid's title, or null while it is not known yet. */
      title?: string | null;
      /** The grid and the cells the id names, or null for an id that names nothing. */
      grid: GridRef | null;
    }
  | {
      /** A bare `@matrix`: the user asking the agent to draft a coverage grid. */
      kind: 'matrix';
      id: '';
    }
  | {
      /** A bare `@audit`: the user asking the agent to audit the grid named after it. */
      kind: 'audit';
      id: '';
    };

/** The badge for a grid reference's id. */
export function gridBadge(id: string, title?: string | null): Reference {
  return { kind: 'grid', id, grid: parseGridId(id), ...(title ? { title } : {}) };
}

const chosenLabel = (chosen: Chosen): string => (chosen === '*' ? 'all' : chosen.join(', '));

/** The cells a grid reference names, said in words: `glare, sunstar × gpu`. */
function gridCells(ref: GridRef): string {
  if (!ref.selection) return '';
  const { rows, cols } = ref.selection;
  if (rows === '*' && cols === '*') return ' · every cell';
  if (rows === '*') return ` · ${chosenLabel(cols)}`;
  if (cols === '*') return ` · ${chosenLabel(rows)}`;
  return ` · ${chosenLabel(rows)} × ${chosenLabel(cols)}`;
}

/**
 * A task's status, in the colour of the state most like it. A blocked
 * task has no such state and is drawn muted.
 */
const TASK_TONE: Record<string, Tone> = {
  todo: 'open',
  in_progress: 'progress',
  done: 'closed',
  review: 'review',
  cancelled: 'cancelled',
};

/** The badge for a diff reference's id. */
export function diffBadge(id: string, status?: string): Reference {
  return { kind: 'diff', id, diff: parseDiffId(id), ...(status ? { status } : {}) };
}

/** A diff's lines as its badge says them: `+12-14`, `−30`. */
function diffLines(diff: DiffReference): string {
  if (diff.line === null) return '';
  const range = diff.endLine === null ? `${diff.line}` : `${diff.line}-${diff.endLine}`;
  return ` ${diff.side === 'old' ? '−' : '+'}${range}`;
}

const DIFF_COLOR = 'border-sky-500/40 bg-sky-500/10 text-sky-700 dark:text-sky-400 hover:bg-sky-500/15';

const SKILL_COLOR = 'border-[#e0a526]/40 bg-[#e0a526]/10 text-[#c98f10] dark:text-[#e0a526] hover:bg-[#e0a526]/15';

/** The words a badge shows. */
export function referenceLabel(ref: Reference): string {
  if (ref.kind === 'chat') return `${ref.name || 'Chat'}${ref.message ? ` · ${linkedNoun(ref.message)}` : ''}`;
  if (ref.kind === 'diff') {
    if (!ref.diff) return ref.id;
    const name = ref.diff.path.split('/').pop() || ref.diff.path;
    return `${ref.diff.commit ? `${ref.diff.commit.slice(0, 7)} ` : ''}${name}${diffLines(ref.diff)}`;
  }
  if (ref.kind === 'task') return ref.id ? `#${ref.id}${ref.title ? ` ${ref.title}` : ''}` : 'New task';
  if (ref.kind === 'merge') return 'Merge branch';
  if (ref.kind === 'matrix') return 'New grid';
  if (ref.kind === 'audit') return 'Audit grid';
  if (ref.kind === 'grid') return ref.grid ? `${ref.title || ref.grid.slug}${gridCells(ref.grid)}` : ref.id;
  return ref.name || ref.id;
}

/** What the pointer says over it. `by` is the provider of the chat it names. */
export function referenceTitle(ref: Reference, by?: ProviderInfo): string {
  if (ref.kind === 'chat') return `Open ${ref.message ? linkedNoun(ref.message) : 'chat'}${by ? ` · ${by.name}` : ''}`;
  if (ref.kind === 'diff') {
    const what = ref.diff?.commit ? `Commit ${ref.diff.commit.slice(0, 7)}` : 'Uncommitted changes';
    return `Open diff · ${what} · ${ref.diff?.path ?? ref.id}`;
  }
  if (ref.kind === 'task') {
    if (!ref.id) return 'Ask the agent to create a task from this message';
    return `Open tasks · #${ref.id}${ref.status ? ` · ${ref.status.replace('_', ' ')}` : ''}`;
  }
  if (ref.kind === 'merge') return 'Asks the agent to merge this branch into the base branch';
  if (ref.kind === 'matrix') return 'Asks the agent to draft a coverage grid of the area this message names';
  if (ref.kind === 'audit') return 'Asks the agent to audit the grid named after it';
  if (ref.kind === 'grid') return `Open grid · ${ref.id}`;
  return ref.description ? `Skill · ${ref.description}` : 'Skill';
}

/*
 * Every reference is one line at its size's height, like every other chip. A
 * long chat or skill name ends in an ellipsis; it used to be let wrap, which in
 * the `@` menu broke a skill's name into a column of letters (bw-mydas.1).
 */
const ONE_LINE = 'min-w-0 max-w-full';

function referenceClass(ref: Reference): string {
  // The colour of a chat's provider comes in as the badge's hue.
  if (ref.kind === 'chat') return cn(ONE_LINE, !ref.provider && classesFor(undefined).badge);
  if (ref.kind === 'diff') return cn(ONE_LINE, DIFF_COLOR);
  if (ref.kind === 'task') return cn(ONE_LINE, classesFor(ref.status ? TASK_TONE[ref.status] : undefined).badge);
  if (ref.kind === 'merge' || ref.kind === 'matrix' || ref.kind === 'audit' || ref.kind === 'grid') return cn(ONE_LINE, classesFor(undefined).badge);
  return cn(ONE_LINE, SKILL_COLOR);
}

/** The marks every badge carries, whichever way it is drawn. */
function referenceMarks(ref: Reference): Record<string, string> {
  return {
    'data-reference-kind': ref.kind,
    'data-reference-id': ref.id,
    ...(ref.kind === 'chat' && ref.provider ? { 'data-provider': ref.provider } : {}),
    ...(ref.kind === 'task' && ref.status ? { 'data-task-status': ref.status } : {}),
  };
}

/** The icon and the words — the inside of every badge. */
function ReferenceFace({ reference, by }: { reference: Reference; by?: ProviderInfo }) {
  const icon =
    reference.kind === 'diff' ? (
      <FileDiff className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    ) : reference.kind === 'task' ? (
      reference.id ? (
        <ListChecks className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
      ) : (
        <ListPlus className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
      )
    ) : reference.kind === 'merge' ? (
      <GitMerge className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    ) : reference.kind === 'grid' ? (
      <Grid3x3 className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    ) : reference.kind === 'matrix' ? (
      <Grid2x2Plus className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    ) : reference.kind === 'audit' ? (
      <ScanSearch className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    ) : reference.kind === 'chat' ? (
      reference.provider ? (
        <SentIcon svg={by?.icon} label={by?.name ?? reference.provider} className="mr-0.5 size-3" />
      ) : (
        <MessageSquare className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
      )
    ) : (
      <Sparkles className="mr-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
    );
  return (
    <>
      {icon}
      <span className="min-w-0 truncate">{referenceLabel(reference)}</span>
    </>
  );
}

const BADGE = { variant: 'primary', appearance: 'outline', shape: 'circle' } as const;

/** The provider whose chat a reference names, by its id. */
function providerOf(ref: Reference): Provider | undefined {
  return ref.kind === 'chat' ? ref.provider : undefined;
}

/**
 * The badge as a drawing: no control, nothing to open. What the composer
 * renders to DOM, and what a message draws where there is nothing to open with.
 */
function ReferenceBadgeLook({
  reference,
  by,
  size = 'sm',
  className,
  testId = 'reference-badge',
}: {
  reference: Reference;
  by?: ProviderInfo;
  size?: 'sm' | 'xs';
  className?: string;
  testId?: string;
}) {
  return (
    <Badge asChild {...BADGE} hue={by?.hue} size={size} className={cn(referenceClass(reference), className)}>
      <span data-testid={testId} {...referenceMarks(reference)}>
        <ReferenceFace reference={reference} by={by} />
      </span>
    </Badge>
  );
}

/** The badge as a control that opens what it names, for a sent message. */
export function ReferenceBadge({
  reference,
  projectId,
  size = 'sm',
  testId = 'reference-badge',
  title,
  className,
}: {
  reference: Reference;
  /** The project the user is in, which a diff or a task is opened in. */
  projectId: string | null;
  size?: 'sm' | 'xs';
  testId?: string;
  /** What the pointer says, when the badge stands for more than it names. */
  title?: string;
  className?: string;
}) {
  const router = useRouter();
  const params = useSearchParams();
  const by = useProvider(providerOf(reference));
  const open = () => {
    if (reference.kind === 'diff') {
      // Shown beside the chat, or as a tab in Files, by whichever tab is
      // reading the address (bw-v79ny.1).
      const tab = params.get('tab') === 'files' ? 'files' : 'chat';
      router.push(addressWith(params, { id: projectId, tab, diff: reference.id }));
    } else if (reference.kind === 'task') {
      // A bare `@task` names no task yet; there is nothing to open.
      if (reference.id) router.push(addressWith(params, { id: projectId, tab: 'tasks', task: lineFrom(reference.id) }));
    } else if (reference.kind === 'merge' || reference.kind === 'matrix' || reference.kind === 'audit') {
      // A request, not a thing: there is nothing to open.
    } else if (reference.kind === 'grid') {
      // The grid in the Tasks tab's Grids view, with the cell open when it names one.
      const grid = reference.grid;
      if (grid) {
        const sel = grid.selection;
        const one = sel && sel.rows !== '*' && sel.cols !== '*' && sel.rows.length === 1 && sel.cols.length === 1
          ? `${sel.rows[0]}:${sel.cols[0]}` : null;
        router.push(addressWith(params, { id: projectId, tab: 'tasks', task: null, view: 'grids', grid: grid.slug, cell: one }));
      }
    } else if (reference.kind === 'chat') {
      const { chat, message } = chatParts(reference.id);
      router.push(addressWith(params, { id: reference.projectId ?? projectId, tab: 'chat', chat, message }));
    } else {
      router.push('/settings?section=library');
    }
  };
  return (
    /* The button inside takes `size="none"`: the badge around it is what sizes
       it. The button is here for what it does — the pointer, the focus ring —
       not for a box of its own (bw-s5op.2). */
    <Tooltip label={title ?? referenceTitle(reference, by)}>
      <Badge asChild {...BADGE} hue={by?.hue} size={size} className={cn(referenceClass(reference), className)}>
        <Button
          type="button"
          variant="foreground"
          size="none"
          className="relative before:absolute before:-inset-2.5 before:content-['']"
          data-testid={testId}
          {...referenceMarks(reference)}
          onClick={(e) => {
            e.stopPropagation();
            open();
          }}
        >
          <ReferenceFace reference={reference} by={by} />
        </Button>
      </Badge>
    </Tooltip>
  );
}

/**
 * The same badge as a DOM element, for the composer.
 *
 * Rendered from the component rather than rebuilt manually, so the composer's
 * badge is the message's badge down to the class list (bw-e9p5.1 is what a hand
 * built second copy turned into).
 *
 * A draft can be drawn before the providers are known. Its badge then takes
 * its provider's icon and colour when they are, in the same element, because
 * the editor holds on to that one.
 */
export function referenceBadgeElement(reference: Reference): HTMLElement {
  const provider = providerOf(reference);
  const known = () => providerInfo(providerList().providers, provider);
  const draw = () => {
    const wrapper = document.createElement('span');
    wrapper.innerHTML = renderToStaticMarkup(
      <ReferenceBadgeLook reference={reference} by={known()} className="mx-0.5 cursor-default" testId="composer-reference" />,
    );
    return (wrapper.firstElementChild as HTMLElement | null) ?? wrapper;
  };
  const element = draw();
  if (provider && providerList().read !== 'ready') {
    const stop = onProviderList(() => {
      if (providerList().read !== 'ready') return;
      stop();
      const now = draw();
      for (const { name, value } of Array.from(now.attributes)) element.setAttribute(name, value);
      element.replaceChildren(...Array.from(now.childNodes));
    });
  }
  return element;
}
