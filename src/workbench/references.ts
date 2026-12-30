/**
 * A file reference — `@path:12-40` — written down once.
 *
 * A reference is the one thing this app says "that file, those lines" with. It
 * is what copying from a diff puts on the clipboard, what typing `@` in the
 * composer inserts, what the composer draws as a badge, and what the transcript
 * draws as a badge that opens the file (bw-gr8y). All four have to agree about
 * what a reference IS, so the grammar lives here and nowhere else, as plain
 * functions with no React and no disk in them.
 *
 * ## What we write, and what we read
 *
 * We write `@path:12-40`. That is the form the manager chose: it is what an
 * agent already writes in prose (`src/paths.ts:42`), so a reference reads as a
 * sentence rather than as markup.
 *
 * We READ more than we write, because the user's other tools write other
 * things. Plugins of JetBrains editors insert `@file#L12-L40`, those of VS Code
 * `@file#5-10`, and some tools insert the bare path. Pasting any of those in
 * must give the same badge as our own form, so all of them parse and only ours
 * is ever produced (`formatReference`).
 *
 * ## What is deliberately NOT a reference
 *
 * `@` is the busiest character in a chat. An email address, a handle, a lone
 * `@` in `email me @ home`, a scoped package: none of them are files. Two rules
 * do most of that work — a reference starts a word, so an `@` with a letter
 * before it is inside something else, which is what an email address is; and a
 * path may not contain whitespace unless it was quoted. Whether the thing it
 * names is really on disk is somebody else's question, answered the same way it
 * is for a bare path (`paths.ts`, `paths-on-disk.ts`).
 */
import { GRID_ID, parseGridId } from '@/workbench/grids/selection';
import { resolvePath, type Rooted } from '@/workbench/paths';

/** What a reference names: a place on disk, and the lines of it that matter. */
export interface Reference {
  /** The path as written, without the `@` and without the line numbers. */
  path: string;
  /** The first line named, or null when no lines were named. */
  line: number | null;
  /** The last line of a range. Null for a single line, and for no line. */
  endLine: number | null;
  /** A trailing slash means a folder, which has no lines and opens as one. */
  kind: 'file' | 'folder';
}

/** A reference found inside a larger text, and where in it it sits. */
export interface FoundReference extends Reference {
  /** The index of the `@`. */
  start: number;
  /** One past the last character of the reference. */
  end: number;
  /** Exactly the characters between those two, as they were written. */
  raw: string;
}

/**
 * What a sentence puts after a reference and never means as part of it. The
 * same list `paths.ts` uses, so `(@src/a.ts:3-9).` ends where a reader would say
 * it ends. A `:` is on the list, which is why the lines are peeled off AFTER
 * this runs and not before: `@a.ts:` names no line, `@a.ts:12` names line 12.
 */
const TRAILING = /[.,;:!?)\]}'"`>]+$/;

/**
 * What may sit immediately before the `@`. Nothing, or something that ends a
 * word: whitespace, or the punctuation a sentence opens a parenthesis with. A
 * letter, a digit, a dot or a slash before it means the `@` is INSIDE something
 * — `user@host`, `node_modules/@types` — and not a reference at all.
 */
const BEFORE = /[\s([{<'"`,;:!?~=]/;

/**
 * Whether an `@` with `charBefore` in front of it can begin a reference at all.
 * Pass the empty string for an `@` at the very start of the text.
 *
 * The composer's `@` menu asks this before it offers anything (bw-gr8y.7), so
 * the menu opens in exactly the places `findReferences` would later read a
 * reference out of — one rule, asked twice, rather than two rules that drift.
 */
export function canBeginReference(charBefore: string): boolean {
  return charBefore === '' || BEFORE.test(charBefore);
}

/** The first character of a path. Excludes the punctuation a sentence uses. */
const PATH_STARTS = /[A-Za-z0-9_.~/\\@$%+-]/;

/** `#L12-L40` and `#L12`, as the plugins of JetBrains editors write them. */
const HASH_LINES = /#L(\d+)(?:-L?(\d+))?$/;
/** `#12-40` and `#12`, as the plugins of VS Code write them. */
const HASH_NUMBERS = /#(\d+)(?:-(\d+))?$/;
/** `:12-40`, `:12`, and `:12:7` — the column nobody opens on. */
const COLON_LINES = /:(\d+)(?:-(\d+)|:\d+)?$/;

/** How much of the line grammar a reader of a token is willing to read. */
export interface LineForms {
  /**
   * Whether a bare `#12` counts as a line. It does in a chat, where the user
   * pasted it out of VS Code. It does NOT in a markdown link, where `#2024` is
   * a heading called 2024 far more often than it is line 2024 (bw-ewem.1).
   */
  bareHash?: boolean;
}

/**
 * The lines peeled off the end of a token, and the path that is left.
 *
 * Exported because a markdown link ends the same ways a reference does —
 * `#L12-L40`, `:42:7` — and one grammar answering both is the point of this
 * file (bw-gr8y.2).
 */
export function peelLines(
  token: string,
  { bareHash = true }: LineForms = {},
): { path: string; line: number | null; endLine: number | null } {
  const shapes = bareHash ? [HASH_LINES, HASH_NUMBERS, COLON_LINES] : [HASH_LINES, COLON_LINES];
  for (const shape of shapes) {
    const at = shape.exec(token);
    if (!at) continue;
    const line = Number(at[1]);
    const last = at[2] === undefined ? null : Number(at[2]);
    return { path: token.slice(0, at.index), line, endLine: last === line ? null : last };
  }
  return { path: token, line: null, endLine: null };
}

/** One path-and-lines, once the `@` and any quotes are off it, as a reference. */
function referenceOf(body: string): Reference | null {
  const token = body.replace(TRAILING, '');
  if (!token) return null;

  const { path, line, endLine } = peelLines(token);
  if (!path || !PATH_STARTS.test(path[0]!)) return null;

  // A trailing slash is the writer saying "the folder", which has no lines. The
  // slash itself is not kept — `formatReference` puts it back — except on the
  // root folder, which IS its slash.
  if (path.endsWith('/')) {
    return {
      path: path.length > 1 ? path.slice(0, -1) : path,
      line: null,
      endLine: null,
      kind: 'folder',
    };
  }
  return { path, line, endLine, kind: 'file' };
}

/** How far a reference beginning at `at` reaches, and what it names. */
function matchAt(text: string, at: number): FoundReference | null {
  if (text[at] !== '@') return null;

  // A quoted path is the only one allowed to hold a space, so it is the only one
  // whose end is not simply the next space.
  if (text[at + 1] === '"') {
    const close = text.indexOf('"', at + 2);
    if (close < 0) return null;
    const inside = referenceOf(text.slice(at + 2, close));
    if (!inside) return null;
    return { ...inside, start: at, end: close + 1, raw: text.slice(at, close + 1) };
  }

  const run = /^\S+/.exec(text.slice(at + 1))?.[0] ?? '';
  const body = run.replace(TRAILING, '');
  const found = referenceOf(body);
  if (!found) return null;
  const end = at + 1 + body.length;
  return { ...found, start: at, end, raw: text.slice(at, end) };
}

/**
 * The one reference a token is, or nothing.
 *
 * The whole of the text has to be that reference — trailing punctuation aside,
 * which belongs to the sentence and not to the path. A lone `@`, an email
 * address and a word with an `@` in the middle of it are all nothing.
 */
export function parseReference(text: string): Reference | null {
  const token = text.trim();
  const found = matchAt(token, 0);
  if (!found) return null;
  if (!/^[.,;:!?)\]}'"`>]*$/.test(token.slice(found.end))) return null;
  return { path: found.path, line: found.line, endLine: found.endLine, kind: found.kind };
}

/**
 * A reference written back out, always in our own form: `@path`, `@path:12`,
 * `@path:12-40`, `@dir/`. Whatever shape it was read in, this is the shape it is
 * written in, so a reference that has been through the app is the reference
 * everything else expects.
 */
export function formatReference(ref: Reference): string {
  const path = ref.kind === 'folder' && !ref.path.endsWith('/') ? `${ref.path}/` : ref.path;
  const lines =
    ref.line === null
      ? ''
      : ref.endLine === null || ref.endLine === ref.line
        ? `:${ref.line}`
        : `:${ref.line}-${ref.endLine}`;
  const body = `${path}${lines}`;
  return /\s/.test(body) ? `@"${body}"` : `@${body}`;
}

/**
 * The path as it reads under a checkout: `src/a.ts` rather than the whole
 * machine path, because that is the path an agent working in that checkout can
 * open. A path that is not under the root keeps all of itself — a short path
 * that leads nowhere is worse than a long one.
 */
export function relativeToRoot(root: string, path: string): string {
  if (!root) return path;
  const base = root.endsWith('/') ? root : `${root}/`;
  return path.startsWith(base) ? path.slice(base.length) : path;
}

/** Something on disk, and the lines of it a reference should name. */
export interface UnderRoot {
  /** The checkout it is being read out of. The reference is written against it. */
  root: string;
  /** Its absolute path on the machine. */
  path: string;
  /** A folder is written with a trailing slash and never with lines. */
  kind?: 'file' | 'folder';
  line?: number | null;
  endLine?: number | null;
}

/**
 * A reference to a file on the machine, written against the checkout it is in.
 *
 * This is the one way the app turns "that thing on disk" into `@src/a.ts:12-40`
 * — the viewer's copy, the tree's Copy reference and the path badges all come
 * through here, so none of them can drift from the grammar above or from each
 * other about what "relative" means.
 */
export function referenceUnder({ root, path, kind = 'file', line = null, endLine = null }: UnderRoot): string {
  return formatReference({ path: relativeToRoot(root, path), line, endLine, kind });
}

/**
 * What a reference is DRAWN as: our own form with the `@` taken off, because the
 * badge around it already says "this is a file" (bw-gr8y.2).
 */
export function referenceLabel(ref: Reference): string {
  return formatReference(ref).replace(/^@"?/, '').replace(/"$/, '');
}

/** A fenced block, terminated or running to the end of the text. */
const FENCE = /^[ \t]*(```+|~~~+)[^\n]*(?:\n[\s\S]*?(?:^[ \t]*\1[^\n]*$|$)|$)/gm;
/** A run of backticks, whatever it holds, up to the same run again. */
const CODE_SPAN = /(`+)[^`]*?\1/g;

/** Where in a text nothing is a reference, because it is code. */
function codeSpans(text: string): Array<[number, number]> {
  const spans: Array<[number, number]> = [];
  for (const m of text.matchAll(FENCE)) {
    if (m.index === undefined) continue;
    spans.push([m.index, m.index + m[0].length]);
  }
  // Both runs come in the order written, so one walk over the fences skips
  // every backtick inside one.
  const fenced = spans.length;
  let fence = 0;
  for (const m of text.matchAll(CODE_SPAN)) {
    if (m.index === undefined) continue;
    while (fence < fenced && spans[fence]![1] <= m.index) fence += 1;
    if (fence < fenced && m.index >= spans[fence]![0]) continue;
    spans.push([m.index, m.index + m[0].length]);
  }
  return spans;
}

/**
 * Every reference in a run of text, in the order it was written, with the span
 * it occupies so a caller can replace exactly those characters.
 *
 * Code is skipped whole: `` `@x` `` and a fenced block are somebody showing what
 * a reference LOOKS like, or a command that happens to contain one, and neither
 * is a file being pointed at.
 */
export function findReferences(text: string): FoundReference[] {
  const code = codeSpans(text);
  const found: FoundReference[] = [];
  let from = 0;

  for (let at = text.indexOf('@'); at >= 0; at = text.indexOf('@', at + 1)) {
    if (at < from) continue;
    if (at > 0 && !BEFORE.test(text[at - 1]!)) continue;
    if (code.some(([start, end]) => at >= start && at < end)) continue;
    // `@chat:…`, `@skill:…` and `@task:…` name one of Atelier's own things,
    // never a file called `chat:…` (`findAtelierReferences`).
    const atelier = atelierAt(text, at);
    if (atelier) {
      from = atelier.end;
      continue;
    }
    // `@skill:` with its id still to come is a reference being written, not a
    // file called `skill` (bw-mydas.1).
    if (KIND_BEGUN.test(text.slice(at, at + 8))) continue;
    const ref = matchAt(text, at);
    if (!ref) continue;
    found.push(ref);
    from = ref.end;
  }

  return found;
}

/**
 * Where a reference actually is on disk, or null when that cannot be worked out
 * yet — a relative path with no folder to hang it on is not an address.
 *
 * The path may already be absolute, or written with `~`, in which case the root
 * has to say where home is; a plain string root is the folder alone.
 */
export function resolveReference(ref: Reference, root: string | Rooted): string | null {
  const where: Rooted = typeof root === 'string' ? { cwd: root, home: '' } : root;
  return resolvePath(ref.path, where);
}

/* ------------------------------------------------------------------ *
 * A reference to one of Atelier's own things.
 * ------------------------------------------------------------------ */

/**
 * What else a reference can name besides a file: another chat, a skill in the
 * agent guidance library, a diff or a task (bw-mi3s).
 *
 * Written `@chat:<id>` and `@skill:standup`. The kind is spelled out because an
 * id alone can have the shape of a file name, and a reference has to mean one
 * thing to the
 * composer, the transcript and the server alike. The server reads the same
 * shapes (`server/src/workbench/references.rs`), and both sides are tested against one
 * list of cases (`atelier-references.cases.json`).
 *
 * `/skill:standup` at the very start of a message is the same skill, asked to be
 * run rather than consulted, and is drawn as the same badge.
 *
 * `@diff:src/a.ts:+12-14` names a change rather than a thing: the uncommitted
 * change to a file, or with a commit in front, `@diff:abc1234:src/a.ts:-30`,
 * what that commit did to it. Its id is a path and lines, so it has a grammar
 * of its own (`parseDiffId`), read the same way on the server (bw-v79ny.1).
 *
 * `@task:12` is task #12 of the chat's project; its id is the number alone. A
 * bare `@task`, a word of its own, is the user asking the agent to make a new
 * task of the message (docs/tasks.md). It is found with an empty id, so it is
 * drawn as a badge and written back as `@task`.
 *
 * A bare `@merge`, likewise a word of its own, is the user asking the agent to
 * merge the chat's branch into the base branch; the server adds what git says
 * about the chat's folder (docs/tasks.md, "Merging"). It has an empty id, and
 * `@merge:…` is nothing.
 *
 * `@grid:camera` is a coverage grid, and `@grid:camera.glare+sunstar.gpu` cells
 * of it: rows, then columns, each `*` or ids joined by `+` (docs/grids.md). Like
 * a diff, its id has a grammar of its own (`parseGridId`), read the same way on
 * the server. A bare `@matrix` asks the agent to draft a grid of the area the
 * message names, and a bare `@audit` to audit the grid whose slug follows it;
 * both have an empty id, like `@task`.
 *
 * Any other `@word:…`, such as one an older transcript wrote, is not a kind and
 * shows as the words it was.
 */
export type AtelierKind = 'chat' | 'skill' | 'diff' | 'task' | 'merge' | 'grid' | 'matrix' | 'audit';

/** The kinds written with an id after a colon. `@merge`, `@matrix` and `@audit` never have one. */
export const ATELIER_KINDS: readonly AtelierKind[] = ['chat', 'skill', 'diff', 'task', 'grid'];

/** An Atelier reference found inside a larger text, and where in it it sits. */
export interface FoundAtelierReference {
  kind: AtelierKind;
  id: string;
  /** The index of the `@`, or of the `/` of a leading skill command. */
  start: number;
  /** One past the id's last character. */
  end: number;
  /** Written as a command at the start of the message: run it, not read it. */
  run: boolean;
}

/**
 * An id: letters, digits, dots, dashes and underscores, starting and ending on a
 * letter or a digit, so the full stop that ends a sentence is the sentence's.
 */
const ATELIER_ID = '[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?';
const KIND_BEGUN = new RegExp('^@(' + ATELIER_KINDS.join('|') + '):');
const ID_KINDS = ATELIER_KINDS.filter((kind) => kind !== 'diff' && kind !== 'grid');
const ATELIER_AT = new RegExp('@(' + ID_KINDS.join('|') + '):(' + ATELIER_ID + ')(?![A-Za-z0-9_])', 'y');
/**
 * An item of a chat, as a link names it (`linkIdOf`): an id that may have colons
 * in it, `tool:<id>`. The colon that ends a clause is the sentence's.
 */
const ITEM_ID = '[A-Za-z0-9](?:[A-Za-z0-9._:-]*[A-Za-z0-9])?';
/** An item of a chat: `#` and its id, right after the chat's. */
const ITEM_AT = new RegExp('#(' + ITEM_ID + ')(?![A-Za-z0-9_])', 'y');
/**
 * A diff's id: a path, perhaps a commit before it and lines after it. It starts
 * the way a path does and ends on a letter or a digit, so the sentence keeps
 * the full stop or colon after it.
 */
const DIFF_AT = /@diff:([A-Za-z0-9._/~][A-Za-z0-9._/~@+:-]*)/y;
const LEADING_SKILL = new RegExp(`^/skill:(${ATELIER_ID})(?![A-Za-z0-9_])`);
/** A task's number: digits, not starting with 0. */
const TASK_NUMBER = /^[1-9][0-9]*$/;
/** A bare `@task`: the word alone, ended by whitespace or the text. */
const NEW_TASK_AT = /@task(?=\s|$)/y;
/** A bare `@merge`: the word alone, ended by whitespace or the text. */
const MERGE_AT = /@merge(?=\s|$)/y;
/** A bare `@matrix` or `@audit`, likewise. */
const MATRIX_AT = /@matrix(?=\s|$)/y;
const AUDIT_AT = /@audit(?=\s|$)/y;
/**
 * A grid, or cells of it: the slug, then perhaps rows and columns. It ends where
 * an id cannot go on, so a sentence keeps its full stop.
 */
const GRID_PART = `(?:\\*|${GRID_ID}(?:\\+${GRID_ID})*)`;
const GRID_AT = new RegExp(`@grid:(${GRID_ID}(?:\\.${GRID_PART}\\.${GRID_PART})?)(?![A-Za-z0-9_*+-])`, 'y');

function atelierAt(text: string, at: number): FoundAtelierReference | null {
  DIFF_AT.lastIndex = at;
  const diff = DIFF_AT.exec(text);
  if (diff) {
    const id = diff[1]!.replace(/[^A-Za-z0-9]+$/, '');
    if (!id || !parseDiffId(id)) return null;
    return { kind: 'diff', id, start: at, end: at + '@diff:'.length + id.length, run: false };
  }
  GRID_AT.lastIndex = at;
  const grid = GRID_AT.exec(text);
  if (grid) {
    if (!parseGridId(grid[1]!)) return null;
    return { kind: 'grid', id: grid[1]!, start: at, end: at + grid[0].length, run: false };
  }
  ATELIER_AT.lastIndex = at;
  const m = ATELIER_AT.exec(text);
  if (m) {
    if (m[1] === 'task' && !TASK_NUMBER.test(m[2]!)) return null;
    const end = at + m[0].length;
    if (m[1] === 'chat') {
      ITEM_AT.lastIndex = end;
      const message = ITEM_AT.exec(text);
      if (message) return { kind: 'chat', id: `${m[2]}#${message[1]}`, start: at, end: end + message[0].length, run: false };
    }
    return { kind: m[1] as AtelierKind, id: m[2]!, start: at, end, run: false };
  }
  // `@task:` with no number after it is not a task, nor a bare `@task`.
  NEW_TASK_AT.lastIndex = at;
  if (NEW_TASK_AT.test(text)) return { kind: 'task', id: '', start: at, end: at + '@task'.length, run: false };
  MERGE_AT.lastIndex = at;
  if (MERGE_AT.test(text)) return { kind: 'merge', id: '', start: at, end: at + '@merge'.length, run: false };
  MATRIX_AT.lastIndex = at;
  if (MATRIX_AT.test(text)) return { kind: 'matrix', id: '', start: at, end: at + '@matrix'.length, run: false };
  AUDIT_AT.lastIndex = at;
  if (AUDIT_AT.test(text)) return { kind: 'audit', id: '', start: at, end: at + '@audit'.length, run: false };
  return null;
}

/**
 * Every Atelier reference in a run of text, in the order written. The same rules
 * as a file reference: it starts a word, and code is skipped whole.
 */
export function findAtelierReferences(text: string): FoundAtelierReference[] {
  const found: FoundAtelierReference[] = [];
  const leading = LEADING_SKILL.exec(text);
  if (leading) found.push({ kind: 'skill', id: leading[1]!, start: 0, end: leading[0].length, run: true });
  if (!text.includes('@')) return found;
  const code = codeSpans(text);
  for (let at = text.indexOf('@'); at >= 0; at = text.indexOf('@', at + 1)) {
    if (at > 0 && !BEFORE.test(text[at - 1]!)) continue;
    if (code.some(([start, end]) => at >= start && at < end)) continue;
    const ref = atelierAt(text, at);
    if (ref) found.push(ref);
  }
  return found;
}

/**
 * A chat reference's chat, and the item in it when it names one:
 * `@chat:<chat>#<item>` is what pasting an item's "Copy link" link writes.
 */
export function chatParts(id: string): { chat: string; message: string | null } {
  const at = id.indexOf('#');
  return at < 0 ? { chat: id, message: null } : { chat: id.slice(0, at), message: id.slice(at + 1) };
}

/** The one form this app writes an Atelier reference in. A bare `@task`, `@merge`, `@matrix` or `@audit` has no id. */
export function formatAtelierReference(kind: AtelierKind, id: string): string {
  return id ? `@${kind}:${id}` : `@${kind}`;
}

/** What the `@` menu's "New task" line writes: a bare `@task` and a space. */
export const NEW_TASK = '@task ';

/** What the `@` menu's "Merge branch" line writes: a bare `@merge` and a space. */
export const MERGE = '@merge ';

/** What the `@` menu's "Draft a coverage grid" line writes. */
export const MATRIX = '@matrix ';

/** What the `@` menu's "Audit a grid" line writes; a grid's slug follows it. */
export const AUDIT = '@audit ';

/**
 * The reference a pasted address of this app stands for (bw-mi3s.5).
 *
 * A chat copied out of the address bar — `…&tab=chat&chat=<id>` — is written
 * as `@chat:<id>`, the reference it names, rather than as a long address the agent cannot open.
 * An item's link (`…&message=<id>`, "Copy link") keeps its item:
 * `@chat:<chat>#<item>`. One whose item cannot be written that way stays a link,
 * rather than becoming a reference to the whole chat. An address of anywhere else, or of anything else here, is left as pasted.
 * `origin` is the app's own, so only this app's addresses are read this way.
 */
export function referenceForAddress(pasted: string, origin: string): string | null {
  const text = pasted.trim();
  if (!text || /\s/.test(text)) return null;
  let address: URL;
  try {
    address = new URL(text, origin);
  } catch {
    return null;
  }
  if (address.origin !== origin || address.pathname !== '/project') return null;
  if (!text.startsWith(origin) && !text.startsWith('/project')) return null;
  const whole = new RegExp('^' + ATELIER_ID + '$');
  const chat = address.searchParams.get('chat');
  if (!chat || !whole.test(chat)) return null;
  const message = address.searchParams.get('message');
  if (!message) return formatAtelierReference('chat', chat);
  if (!new RegExp('^' + ITEM_ID + '$').test(message)) return null;
  return formatAtelierReference('chat', `${chat}#${message}`);
}

/**
 * The reference a paste stands for, or nothing when the paste is ordinary text.
 *
 * Two things pasted whole are one of Atelier's references: an address of this
 * app (`referenceForAddress`), and a reference already written as one, such as
 * the `@chat:<id>` the sidebar's Copy ID puts on the clipboard (bw-93pyq). The
 * composer gives either a space after it, so it is drawn as its badge at once
 * rather than treated as text still being typed. Anything longer, or anything
 * else, is left as pasted.
 */
export function referenceForPaste(pasted: string, origin: string): string | null {
  const text = pasted.trim();
  if (!text || /\s/.test(text)) return null;
  const whole = findAtelierReferences(text);
  // A leading `/skill:<id>` is a command to run, not a reference to read; it
  // stays as pasted.
  if (whole.length === 1 && !whole[0]!.run && whole[0]!.start === 0 && whole[0]!.end === text.length) {
    return formatAtelierReference(whole[0]!.kind, whole[0]!.id);
  }
  return referenceForAddress(text, origin);
}

/* ------------------------------------------------------------------ *
 * A reference to a change.
 * ------------------------------------------------------------------ */

/** What a `@diff:` reference names: which change, to which file, which lines. */
export interface DiffReference {
  /** The commit, or null for what is not committed yet. */
  commit: string | null;
  /** The path from the repository root. */
  path: string;
  /** Which version the lines are counted in: `new` (`+`) or `old` (`-`). */
  side: 'new' | 'old';
  line: number | null;
  /** The last line of a range; null for a single line, and for none. */
  endLine: number | null;
}

const DIFF_LINES = /^([+-]?)(\d+)(?:-(\d+))?$/;
const COMMIT = /^[0-9a-f]{7,40}$/;

/** The id after `@diff:` read back, or null when it names no file. */
export function parseDiffId(id: string): DiffReference | null {
  const segments = id.split(':');
  let side: 'new' | 'old' = 'new';
  let line: number | null = null;
  let endLine: number | null = null;
  const lines = segments.length > 1 ? DIFF_LINES.exec(segments[segments.length - 1]!) : null;
  if (lines) {
    segments.pop();
    side = lines[1] === '-' ? 'old' : 'new';
    line = Number(lines[2]);
    endLine = lines[3] === undefined || Number(lines[3]) === line ? null : Number(lines[3]);
  }
  const commit = segments.length > 1 && COMMIT.test(segments[0]!) ? segments.shift()! : null;
  const path = segments.join(':');
  if (!path) return null;
  return { commit, path, side, line, endLine };
}

/** The id a diff reference is written with, the inverse of `parseDiffId`. */
export function diffId(ref: DiffReference): string {
  const lines =
    ref.line === null
      ? ''
      : `:${ref.side === 'old' ? '-' : '+'}${ref.line}${ref.endLine === null || ref.endLine === ref.line ? '' : `-${ref.endLine}`}`;
  return `${ref.commit ? `${ref.commit}:` : ''}${ref.path}${lines}`;
}

/** A diff reference as it is written: `@diff:src/a.ts:+12-14`. */
export function formatDiffReference(ref: DiffReference): string {
  return formatAtelierReference('diff', diffId(ref));
}

