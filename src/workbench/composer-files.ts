/**
 * Typing `@` in the composer offers the files of the checkout (bw-gr8y.7), and
 * beside them Atelier's own things: tasks, chats and skills (bw-mi3s.4).
 *
 * One question per keystroke, `/api/workbench/mention`, answers all four kinds
 * at once from what the server already holds, grouped by kind with the best
 * group first. Typing `@task:`, `@chat:` or `@skill:` narrows the menu to that
 * kind. Picking a task, chat or skill writes `@kind:id`, which the composer
 * draws at once as the badge the sent message will draw.
 *
 * This is the seam `composer-editor.tsx` left open: a CodeMirror completion
 * source, handed in as `extra`, that turns an `@` into the menu every coding
 * harness has trained the user to expect — a fuzzy search of the worktree,
 * the file's own icon beside its name, and the folder it sits in written dimly
 * after it.
 *
 * ## What is decided here and what is decided on the server
 *
 * Almost nothing about *ranking* is decided here. `/api/fs/find` walks the tree
 * once with git's ignore rules obeyed, keeps the listing, and scores what was
 * typed against it — a hit in the file's own name before a hit anywhere in its
 * path, and the shorter path when two are otherwise equal. So the order the
 * server sends is the order the menu shows, and this file passes
 * `filter: false` to say so. CodeMirror's own filter would re-sort the answer
 * by its own idea of a good match and quietly undo the whole ranking.
 *
 * What is decided here is what an `@` *is* — and that is not decided here
 * either. The characters go in through `formatReference`, the one grammar
 * (`references.ts`), so a reference the menu inserts is the same reference the
 * transcript draws, the file viewer copies, and the parser reads back.
 *
 * ## Why the root arrives as a function
 *
 * `extra` is read once, when the view is built, and the folder a chat works in
 * is not known then: it arrives with the session facts a moment later, and it
 * is the chat's own worktree rather than the project's checkout. So the root is
 * asked for at the moment of the keystroke instead of captured at build.
 */

import { createElement } from 'react';

import {
  acceptCompletion,
  autocompletion,
  completionKeymap,
  completionStatus,
  setSelectedCompletion,
  startCompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
  type CompletionSource,
} from '@codemirror/autocomplete';
import { Prec, StateEffect, StateField, type EditorState, type Extension } from '@codemirror/state';
import { EditorView, ViewPlugin, keymap, tooltips, type ViewUpdate } from '@codemirror/view';
import { formatDistanceToNow } from 'date-fns';
import { AtSign, File, FileDiff, Grid3x3, ListChecks, MessageSquare, Sparkles, type LucideIcon } from 'lucide-react';
import { renderToStaticMarkup } from 'react-dom/server';

import { iconForFile, iconForFolder } from '@/components/file-icon';
import { ICON_FALLBACK, iconUrl } from '@/components/file-icons';
import { diffBadge, gridBadge, referenceBadgeElement, type Reference } from '@/components/reference-badge';
import { tabsListVariants, tabsTriggerVariants } from '@/components/ui/tabs';
import { mention, type FsFoundPath, type MentionOffer, type MentionPlace } from '@/lib/api';
import { reveal, motionAllowed } from '@/lib/interaction-motion';
import { swallowClickAt } from '@/lib/stray-click';
import { cn } from '@/lib/utils';
import { resolvePath } from '@/workbench/paths';
import { knownReal } from '@/workbench/paths-on-disk';
import type { Provider, CommandInfo } from '@/workbench/protocol';
import { learnChat, learnGrid, learnSkill, learnTask, setReferenceAsker } from '@/workbench/reference-names';
import { AUDIT, canBeginReference, formatAtelierReference, formatReference, MATRIX, MERGE, NEW_TASK, type AtelierKind } from '@/workbench/references';

/** How many the menu ever shows. Past this nobody is reading, they are typing. */
const MOST_OFFERED = 20;

/**
 * The characters that still belong to the reference being typed.
 *
 * Whitespace ends it, and so does a second `@`, so `me@example.com` never opens
 * a menu behind the cursor. A quote ends it too: `@"a name with spaces"` is a
 * shape the grammar allows but not one anybody types a search into.
 */
// The backtick is written as `\x60` so no scan of this file for quoted words
// mistakes it for the start of a template string.
const TYPING = /@[^\s@"'\x60]*$/;

/** The last part of a path, and the folder it sits in. */
function split(path: string): { name: string; folder: string } {
  const cut = path.lastIndexOf('/');
  return cut < 0 ? { name: path, folder: '' } : { name: path.slice(cut + 1), folder: path.slice(0, cut) };
}

/**
 * The entry's own image, the one the file tree draws for the same file.
 *
 * A name material has nothing for still gets the plain file or folder icon
 * rather than nothing: the tree can fall back to a Lucide glyph because it is
 * React, but a completion row is plain DOM, and a row with no icon at all sits
 * half a centimetre left of every other row in the list.
 */
function image(found: FsFoundPath): Node {
  const { name } = split(found.path);
  const icon =
    found.kind === 'dir'
      ? (iconForFolder(name, false) ?? ICON_FALLBACK.folder)
      : (iconForFile(name) ?? ICON_FALLBACK.file);
  const drawn = document.createElement('img');
  drawn.src = iconUrl(icon);
  drawn.alt = '';
  drawn.width = 16;
  drawn.height = 16;
  drawn.className = 'cm-fileIcon';
  drawn.setAttribute('aria-hidden', 'true');
  drawn.setAttribute('data-icon', icon);
  return drawn;
}

/** The heading over each kind, and where it sits: the server's order. */
const HEADINGS: Record<MentionOffer['kind'], string> = {
  file: 'Files',
  diff: 'Changes',
  task: 'Tasks',
  chat: 'Chats',
  skill: 'Skills',
  grid: 'Grids',
};

/**
 * The `@` menu's tabs: everything, or one kind at a time.
 *
 * A kind typed after the `@` — `@skill:` — is the tab that is lit, so the typed
 * grammar and the tabs are one choice rather than two that can disagree. A tab
 * picked with the mouse or with Tab removes any typed kind from the word
 * and narrows the menu by asking the server for that kind (bw-mydas.1).
 */
type Scope = 'all' | MentionOffer['kind'];
const SCOPES: readonly Scope[] = ['all', 'file', 'diff', 'task', 'chat', 'skill'];

/** The menu's tabs where the chat is: no Tasks tab where tasks are off. */
function scopesAt(place: MentionPlace): readonly Scope[] {
  return place.tasksOff ? SCOPES.filter((scope) => scope !== 'task') : SCOPES;
}
const SCOPE_NAMES: Record<Scope, string> = { all: 'All', ...HEADINGS };
const TYPED_KIND = /^@(task|chat|skill|diff|grid):/;

const setScope = StateEffect.define<Scope>();

/** The `@` word the cursor is in, if it really begins a reference. */
function typedAt(state: EditorState): { from: number; text: string } | null {
  const head = state.selection.main.head;
  const line = state.doc.lineAt(head);
  const found = TYPING.exec(line.text.slice(0, head - line.from));
  if (!found) return null;
  const from = line.from + found.index;
  if (!canBeginReference(from === 0 ? '' : state.sliceDoc(from - 1, from))) return null;
  return { from, text: found[0] };
}

/** The tab picked, forgotten as soon as the cursor is out of the `@` word. */
const pickedScope = StateField.define<Scope>({
  create: () => 'all',
  update(value, tr) {
    for (const effect of tr.effects) if (effect.is(setScope)) return effect.value;
    if ((tr.docChanged || tr.selection) && !typedAt(tr.state)) return 'all';
    return value;
  },
});

/** The tab that is lit: a kind typed after the `@`, or else the tab picked. */
function scopeOf(state: EditorState): Scope {
  const typed = typedAt(state);
  const kind = typed ? TYPED_KIND.exec(typed.text)?.[1] : undefined;
  return (kind as Scope | undefined) ?? state.field(pickedScope, false) ?? 'all';
}

/** Narrow the open `@` menu to one kind, or widen it to everything. */
function pickScope(view: EditorView, scope: Scope): void {
  const typed = typedAt(view.state);
  if (!typed) return;
  const kind = TYPED_KIND.exec(typed.text);
  view.dispatch({
    effects: setScope.of(scope),
    ...(kind ? { changes: { from: typed.from + 1, to: typed.from + kind[0].length } } : {}),
  });
  startCompletion(view);
}

/**
 * Tab and Shift-Tab: the next or the last tab of the `@` menu. In the `/` menu
 * Tab picks, as it always did. With no menu open the key is not ours.
 */
function tabKey(step: 1 | -1, placeOf: () => MentionPlace) {
  return (view: EditorView): boolean => {
    if (completionStatus(view.state) !== 'active') return false;
    if (!typedAt(view.state)) return step === 1 ? acceptCompletion(view) : false;
    const scopes = scopesAt(placeOf());
    const at = scopes.indexOf(scopeOf(view.state));
    pickScope(view, scopes[(at + step + scopes.length) % scopes.length]!);
    return true;
  };
}

/** Each tab's image: the one its kind's badge carries, and an @ for all. */
const SCOPE_ICONS: Record<Scope, LucideIcon> = {
  all: AtSign,
  file: File,
  diff: FileDiff,
  task: ListChecks,
  chat: MessageSquare,
  skill: Sparkles,
  grid: Grid3x3,
};

/** A key drawn as a key, for the menu's hints. */
function key(label: string): HTMLElement {
  const drawn = document.createElement('kbd');
  drawn.className = 'cm-mentionKey';
  drawn.textContent = label;
  return drawn;
}

/** One hint: the key, then what it does. */
function hint(keys: string[], says: string): HTMLElement {
  const drawn = document.createElement('span');
  drawn.className = 'cm-mentionHintItem';
  for (const each of keys) drawn.append(key(each));
  drawn.append(says);
  return drawn;
}

/**
 * The `@` menu's head and foot.
 *
 * CodeMirror draws the menu itself and has no place for either, so the head
 * is put in as the menu's first child after every update and the foot as its
 * last, and both are put back if the menu was drawn afresh. The list
 * CodeMirror redraws is appended to the menu, so the foot is moved back under
 * it each time.
 *
 * The head is the app's segmented tabs, the look of the Chat, Tasks and Files
 * switch, one per kind with the image that kind's badge carries. The foot
 * names the keys, since Tab switching tabs is not something anyone would guess.
 * The menu is marked with the lit tab, so the list's own heading, which only
 * repeats it, is shown only under All.
 */
const scopeTabs = (placeOf: () => MentionPlace) => ViewPlugin.fromClass(
  class {
    constructor(private readonly view: EditorView) {}

    update() {
      this.view.requestMeasure({ key: this, read: () => null, write: () => this.draw() });
    }

    private draw() {
      const menu = this.view.dom.querySelector<HTMLElement>('.cm-tooltip-autocomplete');
      if (!menu) return;
      let head = menu.querySelector<HTMLElement>(':scope > .cm-mentionHead');
      let foot = menu.querySelector<HTMLElement>(':scope > .cm-mentionFoot');
      if (!typedAt(this.view.state)) {
        head?.remove();
        foot?.remove();
        delete menu.dataset.scope;
        return;
      }
      if (!head) {
        head = this.head();
        menu.prepend(head);
        // The menu is taller by a row; let the tooltip place itself again.
        this.view.requestMeasure();
      }
      if (!foot) foot = this.foot();
      if (menu.lastElementChild !== foot) menu.append(foot);
      const lit = scopeOf(this.view.state);
      menu.dataset.scope = lit;
      for (const tab of Array.from(head.querySelectorAll<HTMLElement>('[role=tab]'))) {
        const on = tab.dataset.scope === lit;
        tab.setAttribute('aria-selected', String(on));
        tab.dataset.state = on ? 'active' : 'inactive';
      }
    }

    private head(): HTMLElement {
      const head = document.createElement('div');
      head.className = 'cm-mentionHead';
      const row = head.appendChild(document.createElement('div'));
      row.className = cn(tabsListVariants(), 'cm-mentionTabs h-8 gap-0.5 p-0.5 sm:h-8');
      row.setAttribute('role', 'tablist');
      row.setAttribute('aria-label', 'Search');
      row.setAttribute('data-testid', 'mention-tabs');
      for (const scope of scopesAt(placeOf())) {
        const tab = row.appendChild(document.createElement('button'));
        tab.type = 'button';
        tab.tabIndex = -1;
        tab.className = cn(
          tabsTriggerVariants(),
          'h-7 gap-1.5 px-2.5 text-xs sm:h-7 data-[state=inactive]:hover:text-foreground [&_svg]:size-3.5 [&_svg]:shrink-0',
        );
        tab.setAttribute('role', 'tab');
        tab.setAttribute('data-testid', 'mention-tab');
        tab.dataset.scope = scope;
        tab.innerHTML = renderToStaticMarkup(createElement(SCOPE_ICONS[scope], { 'aria-hidden': true }));
        tab.append(SCOPE_NAMES[scope]);
        // Focus stays in the line being written, so typing carries on.
        tab.addEventListener('mousedown', (event) => event.preventDefault());
        tab.addEventListener('pointerdown', (event) => {
          event.preventDefault();
          pickScope(this.view, scope);
        });
      }
      const switching = head.appendChild(hint(['Tab'], 'switch'));
      switching.classList.add('cm-mentionSwitch');
      return head;
    }

    private foot(): HTMLElement {
      const foot = document.createElement('div');
      foot.className = 'cm-mentionFoot';
      foot.setAttribute('data-testid', 'mention-keys');
      foot.append(hint(['↑', '↓'], 'move'), hint(['↵'], 'insert'), hint(['Tab', '⇧Tab'], 'section'), hint(['Esc'], 'close'));
      return foot;
    }
  },
);

/** One found path, in the folder `cwd`, as a line of the menu. */
function offer(found: FsFoundPath, rank = 0, cwd = ''): Completion {
  const { name, folder } = split(found.path);
  const folderish = found.kind === 'dir';
  return {
    // The whole reference, so two files of the same name in different folders
    // are two different options rather than one that keeps its first icon.
    label: `@${found.path}`,
    // What is actually read: the name, big, and where it lives, dimmed.
    displayLabel: folderish ? `${name}/` : name,
    detail: folder,
    type: folderish ? 'folder' : 'file',
    section: { name: HEADINGS.file, rank },
    apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
      // A file is finished like a task, a chat or a skill: a space after it,
      // so what is typed next is not glued to its name (bw-mydas.1). A folder
      // is not finished; see below.
      const insert =
        formatReference({
          path: found.path,
          line: null,
          endLine: null,
          kind: folderish ? 'folder' : 'file',
        }) + (folderish ? '' : ' ');
      // The menu just found it, so it is drawn as a file now, not after disk
      // has been asked (`composer-editor.tsx` draws only real files).
      const absolute = resolvePath(found.path, { cwd, home: '' });
      if (absolute) knownReal(absolute);
      view.dispatch({
        changes: { from, to, insert },
        selection: { anchor: from + insert.length },
      });
      // A folder is a step, not an answer: `@src/` reopens the menu already
      // narrowed into it, which is how typing `/` walks down the tree.
      if (folderish) startCompletion(view);
      else if (view.contentDOM && motionAllowed()) {
        const badge = Array.from(view.contentDOM.querySelectorAll('[data-reference]'))
          .find((node) => view.posAtDOM(node) === from);
        reveal(badge ?? view.contentDOM, 'insert-reference', -10, -12);
      }
    },
  };
}

/** What the badge for an offered task, chat or skill draws. */
function referenceOf(found: MentionOffer): Reference {
  // The menu offers things with an id; `@merge`, `@matrix` and `@audit` are
  // lines of their own (mergeBranch, draftGrid, auditGrid).
  const kind = found.kind as Exclude<AtelierKind, 'merge' | 'matrix' | 'audit'>;
  if (kind === 'diff') return diffBadge(found.id, found.status);
  if (kind === 'grid') return gridBadge(found.id, found.label);
  if (kind === 'task') return { kind, id: found.id, title: found.label, status: found.status };
  if (kind === 'chat') {
    return { kind, id: found.id, name: found.label, provider: found.provider as Provider | undefined, projectId: found.projectId ?? null };
  }
  return { kind, id: found.id, name: found.label, description: found.detail };
}

/** Remember the names the menu has seen, so the badge a pick writes has one. */
function learn(found: MentionOffer): void {
  if (found.kind === 'chat' && found.provider) {
    learnChat(found.id, { name: found.label, provider: found.provider as Provider, projectId: found.projectId ?? null });
  } else if (found.kind === 'skill') {
    learnSkill(found.id, { name: found.label, description: found.detail || undefined });
  } else if (found.kind === 'task') {
    learnTask(found.id, { title: found.label, ...(found.status ? { status: found.status } : {}) });
  } else if (found.kind === 'grid') {
    learnGrid(found.id, found.label);
  }
}

/**
 * What tells one chat from another of the same name: when it was last used,
 * and the start of its id.
 */
function chatDetail(found: MentionOffer): string {
  const short = found.id.slice(0, 8);
  const when = found.detail ? new Date(found.detail) : null;
  if (!when || Number.isNaN(when.getTime())) return short;
  return `Active ${formatDistanceToNow(when, { addSuffix: true })} · ${short}`;
}

/**
 * A task, a chat or a skill as a line of the menu: its badge — the very badge
 * picking it writes — and what tells it apart after it.
 */
function atelierOffer(found: MentionOffer, rank: number): Completion {
  const kind = found.kind as Exclude<AtelierKind, 'merge' | 'matrix' | 'audit'>;
  const insert = formatAtelierReference(kind, found.id);
  return {
    label: insert,
    // Every badge already says its name.
    displayLabel: ' ',
    detail: kind === 'skill' || kind === 'diff' || kind === 'task' || kind === 'grid' ? found.detail : kind === 'chat' ? chatDetail(found) : '',
    type: kind,
    section: { name: HEADINGS[kind], rank },
    apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
      // A space after it, so the badge is finished and drawn the moment it is
      // picked rather than left as words still being typed.
      const written = insert + ' ';
      view.dispatch({ changes: { from, to, insert: written }, selection: { anchor: from + written.length } });
    },
  };
}

/**
 * The menu's first line while what is typed could still be `@task`: a new
 * task, made by the agent from the message (docs/tasks.md). It writes a bare
 * `@task ` and is drawn as the badge that becomes.
 */
function newTask(): Completion {
  return {
    label: NEW_TASK.trimEnd(),
    displayLabel: ' ',
    detail: 'Create a task from this message',
    type: 'new-task',
    apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
      view.dispatch({ changes: { from, to, insert: NEW_TASK }, selection: { anchor: from + NEW_TASK.length } });
    },
  };
}

/**
 * The menu's line while what is typed could still be `@merge`: the user
 * asking the agent to merge this branch into the base branch (docs/tasks.md,
 * "Merging"). It writes a bare `@merge `.
 */
function mergeBranch(): Completion {
  return {
    label: MERGE.trimEnd(),
    displayLabel: ' ',
    detail: 'Ask the agent to merge this branch into the base branch',
    type: 'merge',
    apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
      view.dispatch({ changes: { from, to, insert: MERGE }, selection: { anchor: from + MERGE.length } });
    },
  };
}

/**
 * The menu's lines while what is typed could still be `@matrix` or `@audit`
 * (docs/grids.md): drafting a coverage grid of the area the message names, and
 * auditing a grid, whose slug the menu offers next (`auditedGrids`).
 */
function draftGrid(): Completion {
  return {
    label: MATRIX.trimEnd(),
    displayLabel: ' ',
    detail: 'Draft a coverage grid',
    type: 'matrix',
    apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
      view.dispatch({ changes: { from, to, insert: MATRIX }, selection: { anchor: from + MATRIX.length } });
    },
  };
}

function auditGrid(): Completion {
  return {
    label: AUDIT.trimEnd(),
    displayLabel: ' ',
    detail: 'Audit a grid',
    type: 'audit',
    apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
      view.dispatch({ changes: { from, to, insert: AUDIT }, selection: { anchor: from + AUDIT.length } });
      // The grid it audits comes next.
      startCompletion(view);
    },
  };
}

/** Whether the word after the `@` could still be `matrix`, on the menu's first tab. */
export function offersMatrix(typed: string, scope: Scope, tasksOn = true): boolean {
  return tasksOn && scope === 'all' && typed.length > 0 && 'matrix'.startsWith(typed.toLowerCase());
}

/** Whether the word after the `@` could still be `audit`, on the menu's first tab or the Grids one. */
export function offersAudit(typed: string, scope: Scope, tasksOn = true): boolean {
  return tasksOn && (scope === 'all' || scope === 'grid') && typed.length > 0 && 'audit'.startsWith(typed.toLowerCase());
}

/** A bare `@audit` and the slug being typed after it. */
const AUDIT_TYPING = /(?:^|\s)@audit\s+([a-z0-9_-]*)$/;

/**
 * After `@audit `, the project's grids by slug: picking one writes its slug,
 * which is what the audit reads (docs/grids.md, "Audit").
 */
function auditedGrids(placeOf: () => MentionPlace): CompletionSource {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const line = context.state.doc.lineAt(context.pos);
    const typed = AUDIT_TYPING.exec(line.text.slice(0, context.pos - line.from));
    if (!typed) return null;
    const place = placeOf();
    if (!place.cwd || !place.projectId || place.tasksOff) return null;
    const from = context.pos - typed[1]!.length;
    const stale = new AbortController();
    context.addEventListener('abort', () => stale.abort(), { onDocChange: true });
    let found;
    try {
      found = await mention.search(place, typed[1]!, MOST_OFFERED, stale.signal, 'grid');
    } catch {
      return null;
    }
    if (context.aborted) return null;
    const options = found.items.filter((one) => one.kind === 'grid' && !one.id.includes('.')).map((one): Completion => {
      learn(one);
      return {
        label: one.id,
        detail: one.label,
        type: 'grid-slug',
        apply: (view: EditorView, _completion: Completion, at: number, to: number) => {
          const written = one.id + ' ';
          view.dispatch({ changes: { from: at, to, insert: written }, selection: { anchor: at + written.length } });
        },
      };
    });
    return options.length ? { from, options, filter: false } : null;
  };
}

/** Whether the word after the `@` could still be `merge`, on the menu's first tab. */
export function offersMerge(typed: string, scope: Scope, tasksOn = true): boolean {
  return tasksOn && scope === 'all' && typed.length > 0 && 'merge'.startsWith(typed.toLowerCase());
}

/** Whether the word after the `@` could still be `task`, and the tab lets a task in. */
export function offersNewTask(typed: string, scope: Scope, tasksOn = true): boolean {
  return tasksOn && (scope === 'all' || scope === 'task') && 'task'.startsWith(typed.toLowerCase());
}

/** The one line of a menu that found nothing; picking it changes nothing. */
function nothingFound(scope: Scope): Completion {
  return {
    label: ' ',
    displayLabel: scope === 'all' ? 'No results' : `No ${SCOPE_NAMES[scope].toLowerCase()} match`,
    type: 'nothing',
    apply: () => {},
  };
}

/** Everything the server offered, as lines of the menu in its order. */
function lines(found: readonly MentionOffer[], cwd: string): Completion[] {
  const ranks = new Map<string, number>();
  return found.map((one) => {
    if (!ranks.has(one.kind)) ranks.set(one.kind, ranks.size);
    const rank = ranks.get(one.kind)!;
    learn(one);
    return one.kind === 'file'
      ? offer({ path: one.id, kind: one.folder ? 'dir' : 'file' }, rank, cwd)
      : atelierOffer(one, rank);
  });
}

/** The badge for a line of the menu, kept on the line itself for drawing. */
const drawnBadges = new WeakMap<Completion, Reference>();

/** How long the menu waits before asking again for what was still coming. */
const ASK_AGAIN_AFTER = 400;

/**
 * Ask again, a moment from now, for a menu whose answer said some kinds were
 * still coming — the files of a folder as big as the home folder. The menu is
 * open with everything else meanwhile, and nothing is asked if it has closed or
 * the text has changed, since that asks again by itself.
 */
function askAgainSoon(view: EditorView, doc: EditorState['doc']) {
  setTimeout(() => {
    if (view.state.doc === doc && completionStatus(view.state) === 'active') startCompletion(view);
  }, ASK_AGAIN_AFTER);
}

/**
 * What the menu offers for what has been typed after the `@`.
 *
 * Answers nothing at all unless the cursor really is inside a reference — an
 * `@` that begins one, by the same rule `references.ts` reads text with, so an
 * email address is left alone.
 *
 * Each keystroke's question is cancelled as soon as the next keystroke makes it
 * stale, so a slow answer to `@st` never lands on top of the answer to `@sta`.
 */
function offering(placeOf: () => MentionPlace): CompletionSource {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const token = context.matchBefore(TYPING);
    if (!token) return null;
    const before = token.from === 0 ? '' : context.state.sliceDoc(token.from - 1, token.from);
    if (!canBeginReference(before)) return null;

    const place = placeOf();
    if (!place.cwd) return null;

    const stale = new AbortController();
    context.addEventListener('abort', () => stale.abort(), { onDocChange: true });
    const picked = TYPED_KIND.test(token.text) ? 'all' : context.state.field(pickedScope, false) ?? 'all';
    const tasksOn = !place.tasksOff;
    const fresh = offersNewTask(token.text.slice(1), picked, tasksOn) ? newTask() : null;
    if (fresh) drawnBadges.set(fresh, { kind: 'task', id: '' });
    const merge = offersMerge(token.text.slice(1), picked, tasksOn) ? mergeBranch() : null;
    if (merge) drawnBadges.set(merge, { kind: 'merge', id: '' });
    const matrix = offersMatrix(token.text.slice(1), picked, tasksOn) ? draftGrid() : null;
    if (matrix) drawnBadges.set(matrix, { kind: 'matrix', id: '' });
    const audit = offersAudit(token.text.slice(1), picked, tasksOn) ? auditGrid() : null;
    if (audit) drawnBadges.set(audit, { kind: 'audit', id: '' });
    const asked = [fresh, merge, matrix, audit].filter((line): line is Completion => line !== null);
    let found;
    try {
      found = await mention.search(place, token.text.slice(1), MOST_OFFERED, stale.signal, picked === 'all' ? undefined : picked);
    } catch {
      // A checkout that has gone away, or a server that is restarting: the
      // right answer is no menu, not a red line under what they are writing —
      // unless a new task is on offer, which needs nothing from the server.
      return asked.length && !context.aborted ? { from: token.from, options: asked, filter: false } : null;
    }
    if (context.aborted) return null;
    // Where tasks are off, no task or grid is offered.
    if (!tasksOn) found = { ...found, items: found.items.filter((one) => one.kind !== 'task' && one.kind !== 'grid') };

    const options = lines(found.items, place.cwd);
    found.items.forEach((one, at) => {
      if (one.kind !== 'file') drawnBadges.set(options[at]!, referenceOf(one));
    });
    // Unsectioned, so CodeMirror draws it above every group.
    options.unshift(...asked);
    if (found.pending?.length && context.view) askAgainSoon(context.view, context.state.doc);
    // A tab with nothing in it still shows its tabs, or there would be no way
    // back from it but deleting what was typed.
    if (!options.length) options.push(nothingFound(scopeOf(context.state)));
    return {
      from: token.from,
      options,
      // The server's ranking is the ranking. See the note at the top.
      filter: false,
    };
  };
}

/**
 * Ask the server, a batch at a time, about references a badge was drawn for
 * before anybody here had seen what they name — a draft restored after a
 * reload, a chat from another project.
 */
function askAboutNames(placeOf: () => MentionPlace): (kind: AtelierKind, id: string) => void {
  let waiting: string[] = [];
  return (kind, id) => {
    waiting.push(kind + ':' + id);
    if (waiting.length > 1) return;
    queueMicrotask(() => {
      const ids = waiting;
      waiting = [];
      const place = placeOf();
      mention
        .names(place, ids)
        .then((named) => named.items.forEach(learn))
        .catch(() => {});
    });
  };
}

/**
 * The `/` menu: the install's own commands and skills, on the same engine as
 * the `@` menu (bw-mi3s.5).
 *
 * It opens on a slash at the start of a draft that is one unfinished word, the
 * rule the menu drawn above the box used to follow, and picking one writes it
 * into the box — sending is ordinary, because that is how a command is run
 * (§7). The ranking is fuzzy: what was typed may be the start of the name, the
 * start of a skill's id (`/stand` finds `/skill:standup`), inside the name, or
 * its letters in order.
 */
export interface CommandsNow {
  commands: readonly CommandInfo[];
  /** The provider's own commands are still being asked for (bw-zldt.2). */
  pending: boolean;
}

/**
 * The chat's command list as the menu reads it: what it is now, and word when
 * it changes, because the provider's own commands arrive a beat after the box
 * and a menu already open must show them.
 */
export interface CommandFeed {
  now(): CommandsNow;
  set(next: CommandsNow): void;
  subscribe(listener: () => void): () => void;
}

export function commandFeed(): CommandFeed {
  let current: CommandsNow = { commands: [], pending: false };
  const listeners = new Set<() => void>();
  return {
    now: () => current,
    set: (next) => {
      if (next.commands === current.commands && next.pending === current.pending) return;
      current = next;
      for (const listener of listeners) listener();
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** A whole draft that is one word starting with a slash. */
const SLASH_WORD = /^\/(\S*)$/;

/** How well `typed` answers a command, lower first; null when it does not. */
function commandFit(command: CommandInfo, typed: string): number | null {
  if (!typed) return 3;
  const name = command.name.toLowerCase();
  const id = name.startsWith('skill:') ? name.slice('skill:'.length) : null;
  if (name === typed || id === typed) return 0;
  if (name.startsWith(typed) || id?.startsWith(typed)) return 1;
  if (name.includes(typed)) return 2;
  let at = 0;
  for (const letter of typed) {
    at = name.indexOf(letter, at);
    if (at < 0) return null;
    at += 1;
  }
  return 4;
}

/**
 * The commands that answer what was typed after the slash, best first, and in
 * the order the chat announced them among equals. Unbounded, because the
 * provider's own list can run past any cap on its own, and the Atelier rows
 * come after it, so a cap hid every one of them (bw-zldt.1). The menu scrolls.
 */
export function rankCommands(commands: readonly CommandInfo[], typed: string): CommandInfo[] {
  const wanted = typed.toLowerCase();
  return commands
    .map((command, at) => ({ command, at, fit: commandFit(command, wanted) }))
    .filter((one): one is { command: CommandInfo; at: number; fit: number } => one.fit !== null)
    .sort((a, b) => a.fit - b.fit || a.at - b.at)
    .map((one) => one.command);
}

/** Which command a line of the menu is, kept for drawing it. */
const drawnCommands = new WeakMap<Completion, CommandInfo | 'pending'>();
/** A line that writes something other than `/name`: what it writes. */
const drawnNames = new WeakMap<Completion, string>();

function commandOffer(command: CommandInfo): Completion {
  const written = '/' + command.name + ' ';
  const line: Completion = {
    label: '/' + command.name,
    type: 'command',
    apply: (view: EditorView) => {
      // Written into the box rather than sent: they may want to add an argument,
      // and a command is ordinary prompt text either way (§7).
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: written },
        selection: { anchor: written.length },
      });
    },
  };
  drawnCommands.set(line, command);
  return line;
}

/** The line that says more commands are on their way. Picking it does nothing. */
function pendingLine(): Completion {
  const line: Completion = { label: '/', type: 'pending', apply: () => {} };
  drawnCommands.set(line, 'pending');
  return line;
}

/** A slash word that starts at the beginning or after a space, up to the cursor. */
const SLASH_AT_CURSOR = /(?:^|\s)\/(\S*)$/;

/**
 * A skill written as a reference: `@skill:id`, where the slash was. A `/skill:`
 * command only runs at the start of a message, and a reference works anywhere
 * in it, so a box whose text is read as a whole (a workflow stage's prompt)
 * writes skills this way.
 */
function skillMention(command: CommandInfo, from: number): Completion {
  const written = formatAtelierReference('skill', command.name.slice('skill:'.length)) + ' ';
  const line: Completion = {
    label: written.trim(),
    type: 'command',
    apply: (view: EditorView, _completion: Completion, _from: number, to: number) => {
      view.dispatch({ changes: { from, to, insert: written }, selection: { anchor: from + written.length } });
    },
  };
  drawnCommands.set(line, command);
  drawnNames.set(line, written.trim());
  return line;
}

/** The `/` menu of a box that writes skills as references: a slash anywhere. */
function skillsAsMentions(feed: CommandFeed): CompletionSource {
  return (context: CompletionContext): CompletionResult | null => {
    const line = context.state.doc.lineAt(context.pos);
    const typed = SLASH_AT_CURSOR.exec(line.text.slice(0, context.pos - line.from));
    if (!typed) return null;
    const from = context.pos - typed[1]!.length - 1;
    const { commands } = feed.now();
    const skills = commands.filter((command) => command.name.startsWith('skill:'));
    const options = rankCommands(skills, typed[1]!).map((command) => skillMention(command, from));
    if (!options.length) return null;
    return { from, options, filter: false };
  };
}

function commandsOffering(feed: CommandFeed): CompletionSource {
  return (context: CompletionContext): CompletionResult | null => {
    const typed = SLASH_WORD.exec(context.state.doc.toString());
    if (!typed || context.pos !== context.state.doc.length) return null;
    const { commands, pending } = feed.now();
    const options = rankCommands(commands, typed[1]!).map(commandOffer);
    if (pending) options.push(pendingLine());
    if (!options.length) return null;
    return { from: 0, options, filter: false };
  };
}

/** One command as the menu draws it: the name, its argument, what it does. */
function drawCommand(command: CommandInfo | 'pending', shown?: string): HTMLElement {
  const row = document.createElement('span');
  if (command === 'pending') {
    row.setAttribute('data-testid', 'commands-pending');
    row.className = 'cm-commandPending';
    row.textContent = "Loading the provider's commands…";
    return row;
  }
  row.setAttribute('data-testid', 'command-option');
  row.setAttribute('data-command', command.name);
  row.setAttribute('data-kind', command.kind);
  row.className = 'cm-commandRow';
  const name = row.appendChild(document.createElement('span'));
  name.className = 'cm-commandName';
  name.textContent = shown ?? '/' + command.name;
  if (command.argumentHint) {
    const hint = row.appendChild(document.createElement('span'));
    hint.className = 'cm-commandHint';
    hint.textContent = command.argumentHint;
  }
  const said = row.appendChild(document.createElement('span'));
  said.className = 'cm-commandSays';
  said.textContent = command.description;
  if (command.kind === 'skill') {
    const where = row.appendChild(document.createElement('span'));
    where.className = 'cm-commandWhere';
    where.textContent = command.execution === 'shared' ? 'Atelier' : 'skill';
  }
  return row;
}

/**
 * What a menu line is named for a machine: the `/` menu is the command menu it
 * always was, so everything that looked for it by name still finds it.
 */
function nameTheMenu(line: HTMLElement, name: string): void {
  queueMicrotask(() => line.closest('.cm-tooltip-autocomplete')?.setAttribute('data-testid', name));
}

/**
 * The menu opens for a slash however the slash got into the box.
 *
 * CodeMirror opens a menu for a keystroke in its own writing surface. The box
 * has a second door, the form control a machine types into
 * (`composer-editor.tsx`), and a draft put back after a reload comes through
 * neither. A slash word arriving by any of them opens the `/` menu, and so does
 * the chat's command list changing under an open one — the provider's own
 * commands arrive a beat after the box does.
 */
function slashOpens(feed: CommandFeed) {
  return ViewPlugin.fromClass(
    class {
      private readonly stop: () => void;
      /** The words a person closed the menu on; commands arriving later leave them alone. */
      private dismissed: string | null = null;

      constructor(private readonly view: EditorView) {
        // Commands can arrive after the slash does: a chat that is not awake
        // hears what its provider offers only once it wakes. The menu that had
        // nothing to show then opens with them.
        this.stop = feed.subscribe(() => {
          const typed = view.state.doc.toString();
          if (!SLASH_WORD.test(typed)) return;
          if (completionStatus(view.state) === null && typed === this.dismissed) return;
          startCompletion(view);
        });
        // A box built around a slash already written, as a draft it was handed.
        if (SLASH_WORD.test(view.state.doc.toString())) queueMicrotask(() => startCompletion(view));
      }

      update(update: ViewUpdate) {
        if (update.docChanged) {
          this.dismissed = null;
        } else if (completionStatus(update.startState) === 'active' && completionStatus(update.state) === null) {
          // Only a menu they saw is one they closed; one that found nothing to show shut itself.
          this.dismissed = update.state.doc.toString();
        }
        if (!update.docChanged) return;
        // Asked again even while it is open: a line the app put there is not
        // typing, and CodeMirror only asks again for typing.
        if (!SLASH_WORD.test(update.state.doc.toString())) return;
        queueMicrotask(() => startCompletion(this.view));
      }

      destroy() {
        this.stop();
      }
    },
  );
}

/**
 * A tap on a line picks it.
 *
 * CodeMirror picks on `mousedown`, and a phone only produces mouse events if it
 * decides to emulate them — which it declines to on a list it reads the tap as
 * the start of a scroll on, so on a phone picking did nothing at all
 * (bw-ad3r.9). Pointer events arrive for every kind of pointer, so a touch
 * or a pen picks on its own.
 *
 * On the finger's lift, not its landing: a finger lands the same way to scroll
 * the list, and picking on landing chose the first line touched and shut the
 * menu, so it could not be scrolled at all. A scroll ends in `pointercancel`
 * and no `pointerup`, and a lift on another line than the landing is a drag;
 * neither picks.
 *
 * The menu closes on the lift, so the click the browser sends after a tap
 * would land on whatever was behind the line; it is swallowed.
 */
const tapPicks = ViewPlugin.fromClass(
  class {
    private landed: Element | null = null;

    private readonly line = (event: PointerEvent) =>
      // A mouse is served by CodeMirror's own `mousedown`, which also needs no
      // pause after the menu opens.
      event.pointerType === 'mouse' ? null : (event.target as Element | null)?.closest?.('.cm-tooltip-autocomplete li[id]') ?? null;

    private readonly lands = (event: PointerEvent) => {
      this.landed = this.line(event);
      // Prevent the default, so the emulated `mousedown` after the pointer is
      // released does not select the item a second time.
      if (this.landed) event.preventDefault();
    };

    private readonly lifts = (event: PointerEvent) => {
      const line = this.line(event);
      const at = line && line === this.landed ? /-(\d+)$/.exec(line.id) : null;
      this.landed = null;
      if (!at) return;
      event.preventDefault();
      swallowClickAt(event.clientX, event.clientY);
      this.view.dispatch({ effects: setSelectedCompletion(Number(at[1])) });
      acceptCompletion(this.view);
    };

    constructor(private readonly view: EditorView) {
      view.dom.addEventListener('pointerdown', this.lands);
      view.dom.addEventListener('pointerup', this.lifts);
    }

    destroy() {
      this.view.dom.removeEventListener('pointerdown', this.lands);
      this.view.dom.removeEventListener('pointerup', this.lifts);
    }
  },
);

/** The menu's own look: the app's colours, and room for an icon per line. */
const menuTheme = EditorView.theme({
  '.cm-tooltip.cm-tooltip-autocomplete': {
    border: '1px solid hsl(var(--border))',
    borderRadius: '0.625rem',
    backgroundColor: 'hsl(var(--popover))',
    color: 'hsl(var(--popover-foreground))',
    boxShadow: '0 12px 32px -8px rgb(0 0 0 / 0.45), 0 2px 6px rgb(0 0 0 / 0.2)',
    overflow: 'hidden',
  },
  // The `@` menu keeps one width while its tabs change what it lists, so the
  // tabs do not jump about under the pointer.
  '.cm-tooltip.cm-tooltip-autocomplete[data-scope]': { width: 'min(34rem, calc(100vw - 1rem))' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul': {
    fontFamily: 'inherit',
    fontSize: '13px',
    maxHeight: '18rem',
    padding: '0.25rem',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li': {
    display: 'flex',
    alignItems: 'center',
    gap: '0.5rem',
    minHeight: '2rem',
    padding: '0.25rem 0.5rem',
    borderRadius: '0.375rem',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'hsl(var(--accent))',
    color: 'hsl(var(--accent-foreground))',
  },
  '.cm-mentionHead': {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: '0.5rem',
    padding: '0.375rem',
    borderBottom: '1px solid hsl(var(--border))',
  },
  '.cm-mentionTabs': { minWidth: '0', overflowX: 'auto', scrollbarWidth: 'none' },
  '.cm-mentionFoot': {
    display: 'flex',
    flexWrap: 'wrap',
    alignItems: 'center',
    gap: '0.25rem 0.875rem',
    padding: '0.375rem 0.625rem',
    borderTop: '1px solid hsl(var(--border))',
  },
  '.cm-mentionHintItem': {
    display: 'inline-flex',
    alignItems: 'center',
    gap: '0.25rem',
    fontSize: '11px',
    color: 'hsl(var(--muted-foreground))',
    whiteSpace: 'nowrap',
  },
  '.cm-mentionSwitch': { flexShrink: '0', paddingRight: '0.25rem' },
  '.cm-mentionKey': {
    display: 'inline-flex',
    alignItems: 'center',
    justifyContent: 'center',
    minWidth: '1.125rem',
    height: '1.125rem',
    padding: '0 0.25rem',
    borderRadius: '0.25rem',
    border: '1px solid hsl(var(--border))',
    borderBottomWidth: '2px',
    backgroundColor: 'hsl(var(--muted))',
    color: 'hsl(var(--foreground))',
    fontFamily: 'inherit',
    fontSize: '10px',
    lineHeight: '1',
  },
  // A thumb has no Tab or arrow keys to be told about.
  '@media (pointer: coarse)': {
    '.cm-mentionFoot, .cm-mentionSwitch': { display: 'none' },
  },
  '.cm-completion-nothing': {
    justifyContent: 'center',
    minHeight: '3rem',
    color: 'hsl(var(--muted-foreground))',
    cursor: 'default',
  },
  '.cm-completion-nothing[aria-selected]': { backgroundColor: 'transparent !important', color: 'hsl(var(--muted-foreground)) !important' },
  '.cm-fileIcon': { height: '16px', width: '16px', flexShrink: '0' },
  // The badge is kept whole up to most of the line and the words after it give
  // way first. It was let shrink as much as the words, so a skill's badge was
  // squeezed to a few letters wide and broken down the line (bw-mydas.1).
  '.cm-referenceBadge': { maxWidth: '100%', margin: '0' },
  '.cm-optionLead': { display: 'flex', flex: '0 0 auto', width: 'min(12rem, 45%)', minWidth: '0' },
  // A command's line is drawn whole by `drawCommand`.
  '.cm-completion-command .cm-completionLabel, .cm-completion-pending .cm-completionLabel': { display: 'none' },
  '.cm-commandRow': { display: 'flex', alignItems: 'baseline', gap: '0.5rem', minWidth: '0', width: '100%' },
  '.cm-commandName': { flexShrink: '0', fontFamily: 'var(--font-mono, ui-monospace, monospace)' },
  '.cm-commandHint': { flexShrink: '0', fontFamily: 'var(--font-mono, ui-monospace, monospace)', fontSize: '12px', opacity: '0.6' },
  '.cm-commandSays': { minWidth: '0', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', fontSize: '12px', opacity: '0.6' },
  '.cm-commandWhere': {
    marginLeft: 'auto',
    flexShrink: '0',
    borderRadius: '9999px',
    padding: '0 0.4rem',
    fontSize: '11px',
    backgroundColor: 'hsl(var(--secondary))',
    color: 'hsl(var(--secondary-foreground))',
  },
  '.cm-commandPending': { fontSize: '12px', opacity: '0.6' },
  // A chat's, a skill's and a task's badge is its name, so the line has no words of its own.
  '.cm-completion-chat .cm-completionLabel, .cm-completion-skill .cm-completionLabel, .cm-completion-task .cm-completionLabel, .cm-completion-new-task .cm-completionLabel, .cm-completion-merge .cm-completionLabel, .cm-completion-grid .cm-completionLabel, .cm-completion-matrix .cm-completionLabel, .cm-completion-audit .cm-completionLabel': { display: 'none' },
  // `> ul >` to outrank CodeMirror's own heading rule, which underlines it;
  // the tabs above already rule the list off.
  '.cm-tooltip.cm-tooltip-autocomplete > ul > completion-section': {
    display: 'block',
    padding: '0.5rem 0.5rem 0.25rem',
    fontSize: '11px',
    fontWeight: '500',
    opacity: '1',
    color: 'hsl(var(--muted-foreground))',
    borderBottom: 'none',
  },
  // Under one kind's tab the heading would only say the tab again.
  '.cm-tooltip.cm-tooltip-autocomplete[data-scope]:not([data-scope="all"]) > ul > completion-section': { display: 'none' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li + completion-section': {
    marginTop: '0.25rem',
    borderTop: '1px solid hsl(var(--border))',
  },
  '.cm-completionLabel': { flexShrink: '0' },
  // A skill's description is a sentence, read from its start: cut at the
  // end, unlike a folder, whose end is the part that tells.
  '.cm-completion-chat .cm-completionDetail, .cm-completion-skill .cm-completionDetail, .cm-completion-task .cm-completionDetail, .cm-completion-new-task .cm-completionDetail, .cm-completion-merge .cm-completionDetail, .cm-completion-grid .cm-completionDetail, .cm-completion-matrix .cm-completionDetail, .cm-completion-audit .cm-completionDetail, .cm-completion-grid-slug .cm-completionDetail': {
    direction: 'ltr',
    textAlign: 'left',
    marginLeft: '0',
    paddingLeft: '0.25rem',
    flex: '1 1 auto',
    minWidth: '0',
    opacity: '0.7',
  },
  // The folder, after the name and behind it: enough to tell two files of the
  // same name apart, never enough to read before the name itself.
  '.cm-completionDetail': {
    fontStyle: 'normal',
    marginLeft: 'auto',
    paddingLeft: '0.75rem',
    opacity: '0.55',
    overflow: 'hidden',
    textOverflow: 'ellipsis',
    whiteSpace: 'nowrap',
    direction: 'rtl',
    textAlign: 'right',
  },
  // Drawn right to left so a long folder loses its start, not its end; the
  // marks either side keep its dots and slashes in their places, or `.cursor`
  // read `cursor.`.
  '.cm-completionDetail::before, .cm-completionDetail::after': { content: '"\\200E"' },
});

/**
 * The room the menu is allowed to draw in.
 *
 * CodeMirror puts a tooltip wherever there is space between 0 and
 * `documentElement.clientHeight`, and on a phone that is a lie: the keyboard is
 * drawn over the bottom third of the window without changing a single length
 * the layout knows about. The survey found the menu at y=670..752 of an 844px
 * window with only y<508 left to look at — the whole list under the keyboard,
 * at the one moment it is wanted (bw-e3dw.1).
 *
 * So the space is the visual viewport, which is the part of the page the
 * reader can see and the only thing that moves when a keyboard comes up. The
 * numbers are the ones the tooltip is positioned in, which is the window's own
 * frame, so the visual viewport's offset within it is part of the answer. On a
 * desktop the two viewports are the same rectangle and this changes nothing.
 */
function roomToDrawIn(view: EditorView) {
  const page = view.dom.ownerDocument.documentElement;
  const seen = view.dom.ownerDocument.defaultView?.visualViewport;
  if (!seen) return { top: 0, left: 0, bottom: page.clientHeight, right: page.clientWidth };
  return {
    top: seen.offsetTop,
    left: seen.offsetLeft,
    bottom: seen.offsetTop + seen.height,
    right: seen.offsetLeft + seen.width,
  };
}

/**
 * Measure again when the keyboard moves.
 *
 * A keyboard opening is not a layout change and fires no `resize` a tooltip
 * would hear, so a menu already open when it appears would keep the place it
 * was given under the old rectangle.
 */
const followTheKeyboard = ViewPlugin.fromClass(
  class {
    private readonly again: () => void;
    private readonly seen = typeof window === 'undefined' ? null : window.visualViewport;

    constructor(view: EditorView) {
      this.again = () => view.requestMeasure();
      this.seen?.addEventListener('resize', this.again);
      this.seen?.addEventListener('scroll', this.again);
    }

    destroy() {
      this.seen?.removeEventListener('resize', this.again);
      this.seen?.removeEventListener('scroll', this.again);
    }
  },
);

/**
 * The `@` menu, ready to be handed to `ComposerEditor` as `extra`.
 *
 * `placeOf` is asked where the chat is at every keystroke rather than once —
 * see the note at the top of this file.
 *
 * The keymap is `Prec.highest` because Enter, Escape and the arrow keys mean
 * something else in the composer: Enter sends, Escape recalls. While a menu is
 * open those keys are the menu's, and CodeMirror's own handlers stand down
 * when it is shut, so the chat gets them back the moment it closes. For this to
 * hold, `composer-editor.tsx` places `extra` ahead of the chat's own keymap.
 */
export function mentionCompletions(
  placeOf: () => MentionPlace,
  commands: CommandFeed = commandFeed(),
  { skillsAsReferences = false }: { skillsAsReferences?: boolean } = {},
): Extension {
  setReferenceAsker(askAboutNames(placeOf));
  const slash = skillsAsReferences ? skillsAsMentions(commands) : commandsOffering(commands);
  return [
    autocompletion({
      override: [slash, offering(placeOf), auditedGrids(placeOf)],
      // The provider's own list can run past a hundred on its own (bw-zldt.1).
      maxRenderedOptions: 400,
      optionClass: (completion: Completion) => 'cm-completion-' + (completion.type ?? 'file'),
      // Ours are drawn by `addToOptions` below; the built-in ones are a font of
      // little letters that say nothing a file icon does not say better.
      icons: false,
      defaultKeymap: false,
      // Every keystroke asks the server again, and the server answers from a
      // listing it already holds. Filtering the last answer locally instead
      // would use CodeMirror's ranking, which is the one thing this must not do.
      activateOnTyping: true,
      // The box has two doors, the line they see and the form control a machine
      // types into (composer-editor.tsx), and focus moving from one to the other
      // is not leaving. The line closes the menu itself when they leave the box;
      // the form control, which only a machine ever focuses, closes nothing.
      closeOnBlur: false,
      addToOptions: [
        {
          position: 10,
          render: (completion: Completion) => {
            const command = drawnCommands.get(completion);
            if (command) {
              const drawn = drawCommand(command, drawnNames.get(completion));
              nameTheMenu(drawn, 'command-menu');
              return drawn;
            }
            const badge = drawnBadges.get(completion);
            if (badge) {
              const drawn = referenceBadgeElement(badge);
              drawn.classList.add('cm-referenceBadge');
              drawn.setAttribute('data-testid', 'mention-option-badge');
              // A column of one width, so every line's words start together.
              const lead = document.createElement('span');
              lead.className = 'cm-optionLead';
              lead.append(drawn);
              return lead;
            }
            if (completion.type === 'nothing') return null;
            const path = completion.label.slice(1);
            return image({ path, kind: completion.type === 'folder' ? 'dir' : 'file' });
          },
        },
      ],
    }),
    Prec.highest(
      keymap.of([
        ...completionKeymap,
        { key: 'Tab', run: tabKey(1, placeOf) },
        { key: 'Shift-Tab', run: tabKey(-1, placeOf) },
      ]),
    ),
    pickedScope,
    scopeTabs(placeOf),
    tooltips({ tooltipSpace: roomToDrawIn }),
    followTheKeyboard,
    slashOpens(commands),
    tapPicks,
    menuTheme,
  ];
}
