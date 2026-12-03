/**
 * What a chat puts on the manager's screen before they touch a switch.
 *
 * The complaint this answers is theirs, 2026-08-20: "only display the status
 * messages that are relevant to the user... this rate limit event seems to be
 * for the agent. why am i being shown it." Sorting by how BAD a line is had put
 * the machine's own bookkeeping in front of them — a usage limit window opening,
 * the mode a chat started in, a subagent started and finished — and no unit
 * test could see it, because every one of those lines is correct on its own.
 * What was wrong was the set of them, over their own three days of chats.
 *
 * So this reads their real record and answers three questions, using the real
 * sorting and the real driver rather than a copy of either:
 *
 *  1. Of every system message ever written here, which kinds are they, who is
 *     each for, and how many reach their screen unasked?
 *  2. Does any kind draw its own wire name where its sentence should be?
 *  3. Does a chat that has only just opened announce a mode or a model it has
 *     not changed?
 *
 * It exits non-zero when any of the three comes back wrong, and prints the
 * tally either way.
 *
 *   node scripts/chat-shows-what-is-yours.mjs
 *
 * STORE= points it at another record. Nothing is written; the store is opened
 * read-only, so it is safe to run against a workbench that is serving.
 */
// The record and the sorting are both experimental-ish to node — SQLite is
// behind a flag it prints about, and the sorting is TypeScript it strips on the
// way in. Both warnings are noise in front of a table.
import { closeSync, existsSync, openSync, readFileSync, readSync, realpathSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';

// The app's files import each other by the `@/` alias, which only the bundler
// and the typechecker know. Teaching node the same thing has to happen before
// they are LINKED, not merely before they run — so the alias is registered here
// and they are pulled in on the line after, manually (bw-iiv6).
import './at-alias.mjs';

process.removeAllListeners('warning');

const { drawnRows, FAMILIES, forWhom, KINDS_WITH_AN_AUDIENCE, KNOWN_KINDS, OFF_BY_DEFAULT } =
  await import('../src/workbench/system-messages.ts');
const { SDK_TEXT_MESSAGES, sdkMessageKind, SAID_NOTHING, WORDS } = await import('../src/workbench/sdk-message-text.ts');
const { ClaudeDriver } = await import('../workbench/src/drivers/claude.ts');
const { claudeProgram, NAMED } = await import('../workbench/src/claude-program.ts');

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, '..');
const DATA = process.env.XDG_DATA_HOME ?? join(homedir(), '.local', 'share');
const STORE = process.env.STORE ?? join(DATA, 'atelier', 'workbench.db');

const hidden = new Set(OFF_BY_DEFAULT);

// `TABLE=1` asks for one thing — the table, on stdout, ready to paste into the
// doc — so everything the run would otherwise say is withheld until then.
const printing = Boolean(process.env.TABLE);
const say = console.log;
if (printing) console.log = () => {};

/* ------------------------------------------------------------------ *
 * 1. Their own record: every system message, who it is for, what they see.
 * ------------------------------------------------------------------ */

/**
 * The record read back into the rows a conversation draws.
 *
 * Per chat and in order, because a run of one kind folds into a single row and
 * folding across two chats would count a row that nobody has ever seen. The
 * sidecar's own event is nearly the shape the browser folds, so the two fields
 * that differ are renamed here and nothing else is invented.
 */
function linesInTheRecord() {
  // A record that is not there is not a pass. Every verdict below is counted
  // over their real chats, so an empty store makes all eleven of them true and
  // the run comes back green having looked at nothing — which is what it did
  // on this machine for as long as its default path was wrong (bw-cx70.4).
  if (!existsSync(STORE)) {
    console.error(`Record not found: ${STORE}`);
    console.error('Set STORE to the chat database');
    process.exit(2);
  }
  const db = new DatabaseSync(STORE, { readOnly: true });
  const rows = db
    .prepare(`select session_id, seq, json from event where type in ('note', 'notice') order by session_id, seq`)
    .all();
  db.close();

  const chats = new Map();
  for (const row of rows) {
    const e = JSON.parse(row.json);
    const item =
      e.type === 'note'
        ? {
            kind: 'note',
            id: e.noteId ?? `${row.session_id}:${row.seq}`,
            rank: e.rank,
            noteKind: e.kind,
            text: e.text ?? '',
            body: e.body ?? null,
          }
        : {
            kind: 'notice',
            id: `${row.session_id}:${row.seq}`,
            text: e.text ?? '',
            family: e.family,
            audience: e.audience,
          };
    const items = chats.get(row.session_id) ?? [];
    items.push(item);
    chats.set(row.session_id, items);
  }
  return chats;
}

const chats = linesInTheRecord();
// Opened, and empty. The same fault one step further in: a store with no chats
// in it grades nothing, so it says so rather than printing ten green ticks.
if (chats.size === 0) {
  console.error(`No chats found in ${STORE}.`);
  process.exit(2);
}

/**
 * One entry per kind AND audience, because several kinds are split by outcome:
 * a usage limit window closing is theirs and the same window opening is not, and a
 * table that collapsed the pair would report the loud half's audience over the
 * quiet half's count.
 */
const tally = new Map();
let lines = 0;
let rowsDrawn = 0;
let rowsBefore = 0;
let rowsAll = 0;
/** Rows whose sentence is their own wire name, kept to say which chats hold them. */
const wireNamed = new Map();

for (const items of chats.values()) {
  for (const row of drawnRows(items)) {
    if (row.row !== 'machine') continue;
    const at = `${row.kind}\u0000${row.audience}`;
    const seen = tally.get(at) ?? { kind: row.kind, audience: row.audience, family: row.family, lines: 0, rows: 0, drawn: 0 };
    seen.lines += row.lines.length;
    seen.rows += 1;
    rowsAll += 1;
    lines += row.lines.length;
    if (!hidden.has(row.audience)) {
      seen.drawn += 1;
      rowsDrawn += 1;
    }
    // What the same record drew before audience existed: everything the chat
    // was loud enough to give a colour. It is here so the change has a number.
    if (row.family !== 'breathing') rowsBefore += 1;
    tally.set(at, seen);
    for (const line of row.lines) {
      if (line.text.trim() === row.kind) wireNamed.set(row.kind, (wireNamed.get(row.kind) ?? 0) + 1);
    }
  }
}

const wide = (s, n) => String(s).padEnd(n);
const num = (n, w) => String(n).padStart(w);

console.log(`Read ${STORE}`);
console.log(`${chats.size} chats, ${lines} system messages, folded to ${rowsAll} rows.\n`);
console.log(`  ${wide('kind', 34)}${wide('for', 9)}${wide('family', 12)}${num('lines', 6)}${num('rows', 6)}${num('drawn', 7)}`);
for (const seen of [...tally.values()].sort((a, b) => b.lines - a.lines || a.kind.localeCompare(b.kind))) {
  console.log(
    `  ${wide(seen.kind, 34)}${wide(seen.audience, 9)}${wide(seen.family, 12)}${num(seen.lines, 6)}${num(seen.rows, 6)}${num(seen.drawn, 7)}`,
  );
}

const share = rowsAll === 0 ? 0 : Math.round((rowsDrawn / rowsAll) * 100);
console.log(
  `\n  Drawn before they touch a switch: ${rowsDrawn} of ${rowsAll} rows (${share}%). Sorted by loudness alone it was ${rowsBefore}.`,
);

/**
 * The first verdict, and the one their complaint was about.
 *
 * Written as the six things they pointed at on 2026-08-20 rather than as a sum
 * over the audience table, because a check that reads the same table the screen
 * reads can only ever agree with it. This is the ruling itself, in their terms: a
 * window that is merely open, an agent going and coming home unharmed, a rule
 * of their own firing, the app saying it woke a chat up. Re-rule any of them and
 * this goes red.
 */
const HIS_COMPLAINT = [
  ['rate_limit_event', 'detail', 'a usage limit window that is merely open'],
  ['system/task_started', 'detail', 'a subagent being started'],
  ['system/task_notification', 'detail', 'a subagent finishing without error'],
  ['system/hook_started', 'detail', 'a rule of their own starting'],
  ['system/hook_progress', 'detail', 'a rule of their own working'],
  ['system/hook_response', 'note', 'a rule of their own complaining'],
  ['system/status', 'detail', 'the status ping on every request'],
  ['system/memory_recall', 'detail', 'memory being recalled'],
];
const leaked = HIS_COMPLAINT.filter(([kind, rank]) => !hidden.has(forWhom(kind, rank)));

/* ------------------------------------------------------------------ *
 * 2. The live driver: does every kind draw a sentence?
 * ------------------------------------------------------------------ */

/** The body of one function of the driver's source, by the name it is declared under. */
function bodyOf(source, declaration, ends) {
  const at = source.indexOf(declaration);
  if (at < 0) throw new Error(`the driver no longer declares ${declaration.trim()}`);
  const shut = source.indexOf(ends, at);
  return source.slice(at, shut < 0 ? source.length : shut);
}

/**
 * Every kind of message that can end up as a line in the conversation.
 *
 * Read out of the driver rather than listed here, because a list would go stale
 * the first time a kind was added over there — which is how two of them came to
 * print `system/task_updated` where their sentence should be (bw-6jq5.3).
 *
 * Three places know of one, and all three are asked. The sorting function names
 * the kinds somebody has written a sentence for. The one that follows subagent
 * work names more, and the ones it does not finish with fall through to a line.
 * And their own record names whatever the SDK has actually sent this machine,
 * including kinds nobody here has ever heard of — which is the only place the
 * two nameless ones showed up.
 */
function kindsThatReachALine(seenInTheRecord) {
  const source = readFileSync(join(REPO, 'workbench', 'src', 'drivers', 'claude.ts'), 'utf8');
  const written = Array.from(
    bodyOf(source, 'function noteBody(', '\n}\n').matchAll(/case '([\w/_]+)':/g),
  ).map((m) => m[1]);
  const tasks = Array.from(
    bodyOf(source, '  private sawTask(', '\n  private ').matchAll(/case '([\w_]+)':/g),
  ).map((m) => `system/${m[1]}`);
  return Array.from(new Set([...written, ...tasks, ...seenInTheRecord]));
}

/** One wire message per kind, shaped the way the driver reads a kind back. */
function wireFor(kind) {
  const at = kind.indexOf('/');
  return at < 0 ? { type: kind } : { type: kind.slice(0, at), subtype: kind.slice(at + 1) };
}

/** Every note one driver emits while it is fed these messages. */
function notesFrom(messages) {
  const said = [];
  const driver = new ClaudeDriver();
  driver.emit = (e) => {
    if (e.type === 'note') said.push(e);
  };
  const broke = [];
  for (const m of messages) {
    try {
      driver.draw(m);
    } catch (err) {
      broke.push(`${m.subtype ?? m.type}: ${err.message}`);
    }
  }
  return { said, broke };
}

// Only the SDK's own side of the record is asked back of the driver: a line
// the app wrote itself (`app/notice`) never passed through a driver at all, and
// feeding one to this driver would invent a kind it has never been sent.
const known = kindsThatReachALine(
  [...tally.values()].map((seen) => seen.kind).filter((k) => k.startsWith('system/')),
);
const { said: everyNote, broke } = notesFrom(known.map(wireFor));
/**
 * A line that says its own name is a line that says nothing (bw-6jq5.3).
 *
 * Only the name is judged, not an empty sentence: these messages carry no
 * fields, so a kind that says what its message said says nothing here for a
 * reason of this check's own making.
 */
const nameless = everyNote.filter((n) => {
  const words = String(n.text ?? '').trim();
  const tail = n.kind.includes('/') ? n.kind.slice(n.kind.indexOf('/') + 1) : n.kind;
  return words === n.kind || words === tail;
});

/* ------------------------------------------------------------------ *
 * 3. The live driver: what a chat says about itself the moment it opens.
 * ------------------------------------------------------------------ */

const OPENING = [
  { type: 'system', subtype: 'init', session_id: 's1', model: 'claude-opus-5', cwd: '/tmp', permissionMode: 'default' },
  { type: 'system', subtype: 'status', permissionMode: 'default' },
  { type: 'system', subtype: 'status', permissionMode: 'default' },
];
const SWITCHED = [...OPENING, { type: 'system', subtype: 'status', permissionMode: 'bypassPermissions' }];

const modeRows = (messages) =>
  notesFrom(messages).said.filter((n) => n.kind === 'mode' || n.kind === 'model').length;

const onOpening = modeRows(OPENING);
const afterSwitch = modeRows(SWITCHED) - onOpening;

/* ------------------------------------------------------------------ *
 * 4. The SDK's own type file: is every kind, and every state, named?
 * ------------------------------------------------------------------ */

/**
 * The SDK's types, read as text.
 *
 * As text on purpose. The point is to catch the day the SDK grows a state
 * nobody here has read — and a check that imported the types would compile
 * happily against exactly that, because a new member of a union is not a type
 * error anywhere until something switches on it.
 */
const KIT = readFileSync(
  join(REPO, 'workbench', 'node_modules', '@anthropic-ai', 'claude-agent-sdk', 'sdk.d.ts'),
  'utf8',
);

/** One type declaration out of the SDK's file, whole. */
function declared(name) {
  const opens = `declare type ${name} = `;
  const at = KIT.indexOf(opens);
  if (at < 0) return null;
  // A block of fields ends on its own brace; a one-line alias ends on the first
  // semicolon. Told apart by what follows the equals sign, because a block's
  // first field also ends in a semicolon and cutting there loses the rest.
  const body = at + opens.length;
  const shut = KIT[body] === '{' ? KIT.indexOf('\n};', body) : KIT.indexOf(';', body);
  return shut < 0 ? KIT.slice(body) : KIT.slice(body, shut);
}

/** Every string the SDK spells out for one property, following one alias. */
function statesTheKitDeclares(typeName, field) {
  const block = declared(typeName);
  if (block === null) return null;
  const at = block.search(new RegExp(`\\n[ \\t]*${field}\\??:`));
  if (at < 0) return null;
  const said = block.slice(at, block.indexOf(';', at));
  const spelled = Array.from(said.matchAll(/'([^']+)'/g)).map((m) => m[1]);
  if (spelled.length > 0) return spelled;
  // `status: SDKStatus` — the literals are one hop away.
  const alias = said.match(/:\s*([A-Za-z][\w.]*)/);
  const followed = alias ? declared(alias[1].replace(/^\w+\./, '')) : null;
  return followed === null ? null : Array.from(followed.matchAll(/'([^']+)'/g)).map((m) => m[1]);
}

/**
 * Every kind of message the SDK says it can send.
 *
 * Read off the SDKMessage union and then out of each member's own declaration,
 * so a kind the SDK adds is a kind this check knows about the day it lands.
 */
function kindsTheKitDeclares() {
  const union = declared('SDKMessage');
  const members = Array.from(union.matchAll(/\b(SDK\w+)\b/g)).map((m) => m[1]).filter((n) => n !== 'SDKMessage');
  const kinds = new Set();
  const follow = (name, depth) => {
    const block = declared(name);
    if (block === null || depth > 2) return;
    const type = block.match(/^\s*type: '([^']+)'/m);
    if (!type) {
      // An alias over more members — SDKResultMessage is two.
      for (const inner of Array.from(block.matchAll(/\b(SDK\w+)\b/g)).map((m) => m[1])) {
        if (inner !== name) follow(inner, depth + 1);
      }
      return;
    }
    const subtype = block.match(/^\s*subtype: '([^']+)'/m);
    kinds.add(type[1] === 'system' && subtype ? `system/${subtype[1]}` : type[1]);
  };
  for (const name of members) follow(name, 0);
  return [...kinds];
}

/**
 * Every kind the SDK's type file names ANYWHERE, union or no union.
 *
 * The union above answers "would a chat reading SDKMessage know about this?".
 * This answers the different question "is it written down at all?" — and the
 * two differ, so a kind outside the union is not automatically a kind nobody
 * declared (bw-cx70.7).
 */
function kindsTheKitNamesAnywhere() {
  const kinds = new Set();
  for (const spelled of KIT.matchAll(/^\s*type: '([^']+)';/gm)) {
    const after = KIT.slice(spelled.index, spelled.index + 400);
    const subtype = after.match(/^\s*subtype: '([^']+)';/m);
    kinds.add(spelled[1] === 'system' && subtype ? `system/${subtype[1]}` : spelled[1]);
  }
  return [...kinds];
}

/**
 * The SDK's shipped program, read as text as well.
 *
 * The union above is what the SDK SAYS a chat receives; this is what it hands
 * one. Its read loop eats some kinds where they arrive and hands the rest on
 * to whoever is iterating the run — including four the SDKMessage union does
 * not carry, so reading that union alone finds none of them (bw-cx70).
 *
 * Being outside the union is not the same as being written down nowhere, and
 * the check says which is which. `active_goal` IS declared, fully and with a
 * doc comment, as SDKActiveGoalMessage; it is simply reachable only through
 * StdoutMessage, the transport's own union, and never through the one the
 * iterator is typed with. The other three are named nowhere in the file at
 * all. Neither file stands in for the other, so both are read (bw-cx70.7).
 */
const SDK_PROGRAM = readFileSync(
  join(REPO, 'workbench', 'node_modules', '@anthropic-ai', 'claude-agent-sdk', 'sdk.mjs'),
  'utf8',
);

/** From an opening bracket, the run of text up to the one that closes it. */
function balanced(text, at, open, shut) {
  let depth = 0;
  for (let i = at; i < text.length; i += 1) {
    if (text[i] === open) depth += 1;
    else if (text[i] === shut) {
      depth -= 1;
      if (depth === 0) return { body: text.slice(at + 1, i), end: i + 1 };
    }
  }
  return null;
}

/**
 * Every kind the SDK's own read loop hands on to whoever is reading it.
 *
 * The loop is a chain of tests on the message's type. A few end the round
 * themselves — a keep-alive, the control channel, the transcript mirror — and
 * everything else falls through to the queue this app iterates. So a kind
 * counts as handed on unless its own branch drops it, which is why this reads
 * the branch bodies rather than a list of names copied out manually.
 *
 * A loop it cannot find is a fault and not an empty answer: the day the SDK
 * ships a differently built program, this check has to say so rather than
 * quietly fall back to the type file it was already reading.
 */
function kindsTheKitHandsOn() {
  const at = SDK_PROGRAM.indexOf('async readMessages(){');
  const loop = at < 0 ? null : balanced(SDK_PROGRAM, SDK_PROGRAM.indexOf('{', at), '{', '}');
  if (loop === null) return { handedOn: [], loopFound: false };
  const handedOn = new Set();
  for (const test of loop.body.matchAll(/if\(/g)) {
    const cond = balanced(loop.body, test.index + 2, '(', ')');
    if (cond === null || !cond.body.includes('e.type===')) continue;
    const after = loop.body.slice(cond.end);
    const body =
      after[0] === '{' ? (balanced(after, 0, '{', '}')?.body ?? '') : after.slice(0, after.indexOf(';'));
    // Eaten where it arrives: the branch ends the round itself and hands the
    // message to nobody. The transcript mirror's own batcher is not the queue.
    if (body.includes('continue') && !body.includes('inputStream.enqueue(')) continue;
    const types = Array.from(cond.body.matchAll(/e\.type==="([^"]+)"/g)).map((m) => m[1]);
    const subtypes = Array.from(cond.body.matchAll(/e\.subtype==="([^"]+)"/g)).map((m) => m[1]);
    for (const type of types) {
      if (type === 'system' && subtypes.length > 0) for (const sub of subtypes) handedOn.add(`system/${sub}`);
      else handedOn.add(type);
    }
  }
  return { handedOn: [...handedOn], loopFound: true };
}

/**
 * The program that actually writes these messages, and what it declares.
 *
 * The SDK is a pipe, not the author. Four of the kinds it hands on are written
 * by Claude Code itself, and three of those the SDK's type file never names —
 * so where do the field names in the table come from? Read out of the program
 * that produces them: it ships its own schemas, each field beside a sentence
 * saying what it holds, and this reads them there rather than taking anyone's
 * word for it (bw-cx70.8).
 *
 * Read by shape, never by the minifier's names. A build renames every function it
 * has, so the anchor is the kind's own word plus the two fields every message
 * of every kind carries. What comes back is the declaration's own text.
 *
 * The same program the app drives, found the same way the app finds it, so a
 * check that passes here is a check against the Claude Code this machine will
 * actually run.
 */
const PRODUCER_WINDOW = 6000;

function shapesTheProducerDeclares(kinds) {
  const named = claudeProgram();
  if (!named) return { program: null, shapes: new Map() };
  let program = named;
  try {
    program = realpathSync(named);
  } catch {
    // Named and not there. Kept as it was so the failure says which path.
  }
  const shapes = new Map();
  let fd;
  try {
    fd = openSync(program, 'r');
  } catch {
    return { program, shapes };
  }
  try {
    const size = statSync(program).size;
    const CHUNK = 1 << 23;
    const OVERLAP = 1 << 13;
    const buf = Buffer.alloc(CHUNK);
    const window = Buffer.alloc(PRODUCER_WINDOW);
    const wanted = new Map(kinds.map((kind) => [kind, `"${kind.split('/').pop()}"`]));
    for (let at = 0; at < size && shapes.size < wanted.size; at += CHUNK - OVERLAP) {
      const read = readSync(fd, buf, 0, CHUNK, at);
      if (read <= 0) break;
      const text = buf.toString('latin1', 0, read);
      for (const [kind, needle] of wanted) {
        if (shapes.has(kind)) continue;
        for (let found = text.indexOf(needle); found >= 0; found = text.indexOf(needle, found + 1)) {
          const from = Math.max(0, at + found - 200);
          const got = readSync(fd, window, 0, PRODUCER_WINDOW, from);
          const around = window.toString('latin1', 0, got);
          // A declaration and not a mention: every message of every kind carries
          // these two, so text containing the kind's name and both of them is the
          // shape itself rather than a switch arm naming it.
          if (!around.includes('uuid:') || !around.includes('session_id:')) continue;
          shapes.set(kind, around.slice(around.indexOf(needle) >= 0 ? around.indexOf(needle) : 0));
          break;
        }
      }
    }
  } finally {
    closeSync(fd);
  }
  return { program, shapes };
}

/** Every field a fixture carries, one level into `value`, without the envelope. */
function fieldsOfSample(sample) {
  const skip = new Set(['type', 'subtype', 'uuid', 'session_id']);
  const found = new Set();
  const walk = (value, depth) => {
    if (value === null || typeof value !== 'object' || Array.isArray(value) || depth > 1) return;
    for (const [name, child] of Object.entries(value)) {
      if (skip.has(name)) continue;
      found.add(name);
      walk(child, depth + 1);
    }
  };
  walk(sample, 0);
  return [...found];
}

/**
 * Kinds that never become a system message, because the chat draws them as
 * something better. Each one is answered somewhere else on the screen, and the
 * reason is written beside it so that "it does not appear" can be told from
 * "nobody thought about it" — which is the whole fault this check exists for.
 */
const DRAWN_ELSEWHERE = {
  assistant: "the agent's own words, drawn as the reply",
  user: 'what they typed, drawn as their own message',
  result: 'the end of a turn, drawn on the chip that says what the chat is doing',
  stream_event: 'the reply arriving a word at a time',
  tool_progress: 'how long a call has been running, drawn on the call',
  'system/init': 'the chat opening, which is the chat existing',
  'system/task_progress': "what a subagent is doing, drawn on that subagent's own row",
};

const kitDeclared = kindsTheKitDeclares();
const { handedOn, loopFound } = kindsTheKitHandsOn();
/** What the SDK says it sends, and what its program is caught sending. */
const kitKinds = [...new Set([...kitDeclared, ...handedOn])];
/** Handed to a chat, and outside the union the SDK's own iterator is typed with. */
const undeclared = handedOn.filter((kind) => !kitDeclared.includes(kind));
/** Of those, the ones the type file does not name anywhere at all. */
const unwritten = undeclared.filter((kind) => !kindsTheKitNamesAnywhere().includes(kind));

/*
 * 4c. A field name nobody can be caught inventing.
 *
 * The three kinds the type file never names had their shapes read off the
 * program that writes them — and until this check, nothing said so twice. The
 * fixtures under them use the same names as the code they exercise, so a name
 * read wrong would pass every test, pass this check, and quietly send every
 * real message of that kind to the fallback line: the user would see "the
 * machine said something this build has no words for" forever and no run would
 * ever go red (bw-cx70.8).
 *
 * So every field the table's own fixture carries has to appear in the shape the
 * producing program declares for that kind. A kind whose shape cannot be found
 * fails, and so does a machine with no Claude Code on it: a check that reports
 * green because it found nothing to read is the fault this check was built
 * against.
 */
const OUTSIDE_THE_TYPE_FILE = undeclared.filter((kind) => kind in WORDS);
const { program: producer, shapes: producerShapes } = shapesTheProducerDeclares(OUTSIDE_THE_TYPE_FILE);
const guessed = [];
const unreadable = [];
for (const kind of OUTSIDE_THE_TYPE_FILE) {
  const shape = producerShapes.get(kind);
  if (shape === undefined) {
    unreadable.push(kind);
    continue;
  }
  const fields = new Set();
  for (const state of Object.keys(WORDS[kind].states)) {
    for (const field of fieldsOfSample(WORDS[kind].sample(state))) fields.add(field);
  }
  for (const field of fields) {
    if (!new RegExp(`\\b${field}\\s*:`).test(shape)) guessed.push(`${kind}.${field}`);
  }
}

const cased = new Set(known);
const undecided = kitKinds.filter(
  (kind) => !cased.has(kind) && !(kind in SAID_NOTHING) && !(kind in DRAWN_ELSEWHERE),
);

/**
 * Every kind whose sentence the driver goes to the words table for.
 *
 * Read out of the driver's own switch: a case that calls `saidOf` has no
 * wording of its own worth the name, only a fallback for a state nobody has
 * met. So a kind that asks the table and is not in it draws that fallback at
 * every reader, forever, and no other check here would say so — the states
 * sweep walks the table, and a kind missing from the table is a kind it never
 * reaches (bw-cx70).
 */
function kindsThatAskTheTable() {
  const source = readFileSync(join(REPO, 'workbench', 'src', 'drivers', 'claude.ts'), 'utf8');
  const cases = bodyOf(source, 'function noteBody(', '\n}\n').split(/\n {4}case '/);
  const asking = [];
  for (const part of cases.slice(1)) {
    const kind = part.slice(0, part.indexOf("'"));
    // A run of cases falling into one body: the sentence belongs to all of them.
    const body = part.slice(0, part.search(/\n {4}(?:case '|default:)/) + 1 || undefined);
    if (body.includes('saidOf(kind')) asking.push(kind);
  }
  return asking;
}

/** A kind that asks the words table for its sentence and is not in it. */
const wordless = kindsThatAskTheTable().filter((kind) => !(kind in WORDS));

/**
 * A kind that reaches a line and nobody has filed.
 *
 * The list above asks the SDK what it sends; this asks the app what it draws,
 * which is the half a driver case can fake. A case is not a ruling: the family
 * a line lands in is read off `BY_KIND` as it is drawn, and its reader off
 * `FOR` or off the state's own word — so a kind with a sentence and neither
 * entry draws into whichever heap the default happens to be, which is how a
 * line nobody chose ends up in front of them (bw-cx70).
 */
const unruled = known.filter((kind) => {
  if (kind in SAID_NOTHING || kind in DRAWN_ELSEWHERE) return false;
  const filed = KNOWN_KINDS.includes(kind);
  const read = KINDS_WITH_AN_AUDIENCE.includes(kind) || kind in WORDS;
  return !filed || !read;
});

/** A state the SDK spells out that this app has no word and no ruling for. */
const unnamed = [];
/** A state this app names that the SDK no longer declares, and never called its own. */
const invented = [];
for (const [kind, words] of Object.entries(WORDS)) {
  const ours = new Set(Object.keys(words.ours));
  const theirs = words.kit === null ? null : statesTheKitDeclares(words.kit.type, words.kit.field);
  if (words.kit !== null && theirs === null) {
    unnamed.push(`${kind}: the SDK no longer declares ${words.kit.type}.${words.kit.field}`);
    continue;
  }
  for (const state of theirs ?? []) {
    if (state !== 'null' && !(state in words.states)) unnamed.push(`${kind}.${state}`);
  }
  for (const state of Object.keys(words.states)) {
    if (!ours.has(state) && !(theirs ?? []).includes(state)) invented.push(`${kind}.${state}`);
  }
}

/* ------------------------------------------------------------------ *
 * 5. Every kind in every state, through the real driver: whose words?
 * ------------------------------------------------------------------ */

/**
 * A word that could only have come off the wire.
 *
 * Not a list of the SDK's own strings, because half of them are ordinary
 * English a sentence is entitled to — a subagent really did fail, a rule really
 * did run. What no sentence ever wants is a word SHAPED like an identifier:
 * one with an underscore inside it, or a capital letter inside it. That is
 * exactly the class that reached their screen — `allowed_warning`, `PreToolUse`,
 * `error_max_turns`, `api_retry` — and no English word is ever mistaken for it.
 */
const OFF_THE_WIRE = /\b[a-z]+(?:_[a-z]+)+\b|\b[a-z]+[A-Z]\w*\b|\b[A-Z][a-z]+[A-Z]\w*\b/;

/** Every kind and state the table names, one message each, through the driver. */
const everyState = [];
for (const [kind, words] of Object.entries(WORDS)) {
  for (const state of Object.keys(words.states)) everyState.push({ kind, state, words });
}

const spoke = [];
for (const { kind, state, words } of everyState) {
  const { said } = notesFrom([words.sample(state)]);
  const note = said.find((n) => n.kind === kind) ?? null;
  spoke.push({ kind, state, note, want: words.states[state] });
}

/**
 * A field the message never carried, printed at them anyway.
 *
 * `Retrying (undefined of undefined)` — the same fault as a wire word by
 * another road: a sentence built by pasting a field in, and no answer for the
 * message that does not carry it (bw-iiv6.15).
 */
const NOTHING_THERE = /\b(?:undefined|NaN|\[object Object\])\b|""(?!\w)/;

/** A drawn line still carrying a word from the wire. */
const wired = spoke.filter(({ note }) => note && OFF_THE_WIRE.test(String(note.text)));
/**
 * A drawn line printing a field that was never there.
 *
 * Both sweeps, because the two halves of this check reach different kinds: the
 * states sweep only reaches a kind with states, and `Retrying (undefined of
 * undefined)` came from one without any.
 */
const hollow = [
  ...spoke.filter(({ note }) => note && NOTHING_THERE.test(String(note.text))),
  ...everyNote
    .filter((n) => NOTHING_THERE.test(String(n.text ?? '')))
    .map((n) => ({ kind: n.kind, state: 'no state', note: n })),
];

/** A state that draws nothing at all, so nobody can read what happened. */
const silent = spoke.filter(({ note }) => note === null);
/** A state whose line lands in front of the wrong reader. */
const misfiled = spoke.filter(
  ({ note, want }) => note && (note.audience ?? forWhom(note.kind, note.rank)) !== want.who,
);

/**
 * And the same question of the record: every row it draws, in whose words.
 *
 * Every row, not only the ones switched on, because the switch is theirs and the
 * English is not conditional on it. A sentence is written down when the line is
 * written, so a fixed wording never reaches a chat that already holds one
 * (bw-x6hb) — which is why old lines are restated as they are drawn, and why
 * this counts what comes out of the drawing rather than what went in.
 */
const drawnWired = [];
for (const [session, items] of chats.entries()) {
  for (const row of drawnRows(items)) {
    if (row.row !== 'machine') continue;
    for (const line of row.lines) {
      const wire = OFF_THE_WIRE.exec(line.text) ?? NOTHING_THERE.exec(line.text);
      if (wire) drawnWired.push({ session, kind: row.kind, word: wire[0], text: line.text });
    }
  }
}
/** Which kinds they are, since one bad sentence is usually hundreds of rows. */
const wiredKinds = [...new Set(drawnWired.map((d) => `${d.kind} (${d.word})`))];


/* ------------------------------------------------------------------ *
 * 5b. The fields the SDK itself spells out as code words.
 * ------------------------------------------------------------------ */

/**
 * A field whose own doc comment describes it as an identifier.
 *
 * The kinds sweep above sends each kind a message carrying no fields, so a line
 * that pastes a field in draws an empty gap and passes — which is how "Shutting
 * down: host_exit" sat there through every step this check has (bw-iiv6.19).
 * One class of field cannot be let through that gap: the ones the SDK's own
 * comment spells out with a code word — "a short snake_case reason set by the
 * host CLI", `host_exit`, `remote_control_disabled`. They are read out of the
 * type file with the SDK's own example, so the day it documents another one
 * this check covers it without being told.
 */
function codeWordFields() {
  const found = [];
  for (const decl of KIT.matchAll(/declare type (SDK\w+) = \{([\s\S]*?)\n\};/g)) {
    const body = decl[2];
    const type = /\n\s*type\??:\s*'([^']+)'/.exec(body)?.[1];
    if (!type) continue;
    const sub = /\n\s*subtype\??:\s*'([^']+)'/.exec(body)?.[1];
    for (const field of body.matchAll(/\/\*\*([\s\S]{0,600}?)\*\/\s*\n\s*(\w+)\??:\s*([^;\n]+);/g)) {
      const [, says, name, holds] = field;
      if (!holds.includes('string')) continue;
      const example = /'([a-z]+(?:_[a-z]+)+)'/.exec(says)?.[1];
      if (example) found.push({ kind: sub ? `${type}/${sub}` : type, field: name, example });
    }
  }
  return found;
}

const codeWords = codeWordFields();

/** Each of them, carrying the SDK's own example, through the real driver. */
const pasted = [];
for (const { kind, field, example } of codeWords) {
  const { said } = notesFrom([{ ...wireFor(kind), [field]: example }]);
  for (const note of said) {
    if (String(note.text).includes(example)) pasted.push({ kind, field, example, text: note.text });
  }
}


/* ------------------------------------------------------------------ *
 * 7. The written record: does the doc carry the same table the code does?
 * ------------------------------------------------------------------ */

/**
 * The table §8.2.4.1 shows a reader, built out of what the driver actually
 * draws rather than out of what somebody remembered it drew.
 *
 * The doc asked for "every kind, what its line says, and who it is for" and
 * carried three rows of counts instead, because a table transcribed manually is
 * a table that goes stale the first time a sentence is reworded (bw-iiv6.10).
 * This one is printed from the driver's own output — `TABLE=1` prints it fresh
 * for pasting — and the doc's copy is compared against it, so a state that
 * gains a sentence and never reaches the page fails the run.
 */
function tableOfEveryLine() {
  const rows = [];
  for (const { kind, state, note } of spoke) {
    if (!note) continue;
    rows.push(`| \`${kind}\` | \`${state}\` | ${String(note.text).replace(/\|/g, '\\|')} | ${note.audience ?? forWhom(kind, note.rank)} |`);
  }
  for (const note of everyNote) {
    if (WORDS[note.kind]) continue;
    rows.push(`| \`${note.kind}\` | — | ${String(note.text).replace(/\|/g, '\\|')} | ${note.audience ?? forWhom(note.kind, note.rank)} |`);
  }
  for (const [kind, why] of Object.entries(SAID_NOTHING)) {
    rows.push(`| \`${kind}\` | — | *nothing, on purpose: ${why}* | — |`);
  }
  for (const spokenWords of SDK_TEXT_MESSAGES) {
    const opening = spokenWords.opens[0];
    rows.push(`| \`${spokenWords.kind}\` | — | *quoted whole* — "${opening}…" | ${forWhom(spokenWords.kind, 'note')} |`);
  }
  return [
    '| kind | state | the line it draws | for |',
    '|---|---|---|---|',
    ...rows.sort((a, b) => a.localeCompare(b)),
  ].join('\n');
}

const EVERY_LINE_SAYS = tableOfEveryLine();
if (printing) {
  console.log = say;
  say(EVERY_LINE_SAYS);
  process.exit(0);
}

const DOC = readFileSync(join(REPO, 'docs', 'agent-workbench.md'), 'utf8');
const inTheDoc = /<!-- every-line-says -->\n([\s\S]*?)\n<!-- \/every-line-says -->/.exec(DOC);
const docStale = (inTheDoc?.[1] ?? null) !== EVERY_LINE_SAYS;

/* ------------------------------------------------------------------ *
 * 6. The SDK talking in the chat's own voice.
 * ------------------------------------------------------------------ */

/**
 * The openings the SDK declares for its own sentences, read out of the same
 * file and for the same reason: these are the lines it writes INTO a
 * conversation rather than about one, so nothing about them has a kind on it
 * and the sentence is the only thing to go on. The SDK publishes four lists of
 * them and tells a consumer to route each list somewhere different; this app
 * is that consumer (bw-iiv6.12).
 */
function openingsTheKitDeclares(name) {
  const opens = `export declare const ${name}: readonly [`;
  const at = KIT.indexOf(opens);
  if (at < 0) return null;
  const ends = KIT.indexOf('];', at);
  const body = KIT.slice(at + opens.length, ends);
  return Array.from(body.matchAll(/'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)"/g)).map((m) =>
    (m[1] ?? m[2]).replace(/\\(.)/g, '$1'),
  );
}

/** An opening the SDK declares that no sentence here recognises. */
const unspoken = [];
/** An opening this app watches for that the SDK has stopped declaring. */
const dropped = [];
/** A sentence of the SDK's own that draws without a family or without a reader. */
const unfiled = [];

for (const spoken of SDK_TEXT_MESSAGES) {
  const theirs = spoken.kit === null ? null : openingsTheKitDeclares(spoken.kit);
  if (spoken.kit !== null && theirs === null) {
    dropped.push(`${spoken.kind}: the SDK no longer declares ${spoken.kit}`);
    continue;
  }
  for (const opening of theirs ?? []) {
    if (sdkMessageKind(`${opening} — and the rest of the line`) !== spoken.kind) unspoken.push(`${spoken.kit}: ${opening}`);
  }
  for (const opening of spoken.opens) {
    if (theirs !== null && !theirs.includes(opening)) dropped.push(`${spoken.kind}: ${opening}`);
  }
  // And the whole way through, as a chat draws it: the sentence must come back
  // as the machine talking, with a family and a reader of its own.
  for (const opening of spoken.opens) {
    const rows = drawnRows([
      { kind: 'message', id: `spoken-${opening}`, role: 'assistant', text: `${opening} · at 3:50pm`, images: [], done: true, parentId: null },
    ]);
    const row = rows[0];
    if (row?.row !== 'machine' || row.kind !== spoken.kind) unfiled.push(`${spoken.kind}: ${opening} draws as an ordinary answer`);
    else if (!FAMILIES.includes(row.family)) unfiled.push(`${spoken.kind}: ${opening} has no family`);
  }
}

/**
 * The same question of their own record: how many of these they have been sent, and
 * how many of them a chat now draws as what they are.
 *
 * Read from the chat's own messages rather than from the machine's, because
 * that is the whole of the fault — they arrive on the side of the record that
 * holds their answers.
 */
let recorded = null;

/** Every chat in their record, as the messages a chat would draw. Read once. */
function theRecord() {
  if (recorded !== null) return recorded;
  const db = new DatabaseSync(STORE, { readOnly: true });
  const rows = db.prepare('select session_id, role, text, at from message order by session_id, at').all();
  db.close();
  recorded = new Map();
  for (const row of rows) {
    const items = recorded.get(row.session_id) ?? [];
    items.push({
      kind: 'message',
      id: `${row.session_id}:${items.length}`,
      role: row.role,
      text: row.text ?? '',
      images: [],
      done: true,
      parentId: null,
    });
    recorded.set(row.session_id, items);
  }
  return recorded;
}

function spokenInTheRecord() {
  const chats = theRecord();
  let lines = 0;
  let rows_ = 0;
  let their = 0;
  const chatsHolding = new Set();
  const byKind = new Map();
  for (const [id, items] of chats) {
    for (const row of drawnRows(items)) {
      if (row.row !== 'machine' || !row.kind.startsWith('kit/')) continue;
      lines += row.lines.length;
      rows_ += 1;
      chatsHolding.add(id);
      if (!hidden.has(row.audience)) their += 1;
      byKind.set(row.kind, (byKind.get(row.kind) ?? 0) + row.lines.length);
    }
  }
  return { lines, rows: rows_, their, chats: chatsHolding.size, byKind };
}

const spokenHere = spokenInTheRecord();

console.log(
  `\n  The SDK talking in a chat's own voice: ${spokenHere.lines} sentences in ${spokenHere.chats} chats, folded to ${spokenHere.rows} rows, ${spokenHere.their} of them theirs.`,
);
for (const [kind, count] of [...spokenHere.byKind.entries()].sort((a, b) => b[1] - a[1])) {
  console.log(`  ${wide(kind, 34)}${wide(forWhom(kind, 'note'), 9)}${num(count, 6)}`);
}


/* ------------------------------------------------------------------ *
 * 6b. What the SDK writes in the user's name.
 * ------------------------------------------------------------------ */

/**
 * Text nobody types.
 *
 * Deliberately NOT the table's own list of shapes: a check that asked
 * `notHisWords` whether a line was the SDK's could only ever agree with it.
 * These are six structural tells instead, each one read off their own record
 * and not one of them a wording — a message that IS one tagged block, one
 * that OPENS with a tagged block and carries their own line after it, a message
 * that is one bracketed marker, a shouted disclaimer in capitals, a
 * terminal's own colour codes, and prose that writes about them in the third
 * person while standing in their name. A person sending one of these as an
 * entire message is rare enough to cost them one grey chip; the SDK sends 63
 * of them.
 */
const NOT_TYPED = [
  ['one tagged block', /^<[a-z][\w-]*(?:\s[^>]*)?>[\s\S]*<\/[a-z][\w-]*>$/],
  ['a tagged block at the front', /^<([a-z][\w-]*)(?:\s[^>]*)?>[\s\S]*<\/\1>/],
  ['one bracketed marker', /^\[[^\n\]]+\]$/],
  ['a disclaimer in capitals', /^\[[A-Z][A-Z –-]{6,}\]/],
  ['a terminal colour code', /\u001B\[/],
  ['them written about in the third person', /^The user /],
];

/**
 * The same question of their record, on the third door: how many messages
 * standing in their name did they never write, and how many of those does a chat
 * now draw as something other than words they typed.
 *
 * A message the SDK only WRAPPED — a slash command, something they sent
 * mid-turn — is theirs, and passes by having the wrapper taken off. So the
 * question asked here is whether the drawn text is still the stored text, not
 * whether a system message came back.
 *
 * One message at a time on purpose: folding is about a line's neighbours, and
 * this is about the line.
 */
function inHisNameInTheRecord() {
  let their = 0;
  let notHis = 0;
  let filed = 0;
  let unwrapped = 0;
  const byKind = new Map();
  const stillDrawnAsHis = [];
  for (const items of theRecord().values()) {
    for (const item of items) {
      if (item.role !== 'user') continue;
      const said = item.text.trim();
      const tell = NOT_TYPED.find(([, shape]) => shape.test(said));
      if (!tell) {
        their += 1;
        continue;
      }
      notHis += 1;
      const row = drawnRows([item])[0];
      if (row?.row === 'machine') {
        filed += 1;
        const at = `${row.kind} ${row.audience}`;
        byKind.set(at, (byKind.get(at) ?? 0) + 1);
      } else if (row?.row === 'other' && row.item.text.trim() !== said) {
        unwrapped += 1;
      } else {
        stillDrawnAsHis.push(`${tell[0]}: ${said.slice(0, 60).replace(/\n/g, ' ')}`);
      }
    }
  }
  return { their, notHis, filed, unwrapped, byKind, stillDrawnAsHis };
}

const hisName = inHisNameInTheRecord();

console.log(
  `\n  Messages standing in their name: ${hisName.their + hisName.notHis}, and ${hisName.notHis} of them are the SDK's — ${hisName.filed} drawn as system messages, ${hisName.unwrapped} unwrapped back to what they typed.`,
);
for (const [at, count] of [...hisName.byKind.entries()].sort((a, b) => b[1] - a[1])) {
  const [kind, who] = at.split(' ');
  console.log(`  ${wide(kind, 34)}${wide(who, 9)}${num(count, 6)}`);
}

/* ------------------------------------------------------------------ *
 * The verdicts.
 * ------------------------------------------------------------------ */

const mark = (ok) => (ok ? '✓' : '✗');
const faults = [];

if (leaked.length > 0) faults.push(`${leaked.length} kinds on the machine's own side are drawn unasked`);
if (nameless.length > 0) faults.push(`${nameless.length} kinds draw their own wire name`);
if (broke.length > 0) faults.push(`${broke.length} kinds crashed the driver`);
if (undecided.length > 0) faults.push(`${undecided.length} kinds the SDK sends, nobody has decided about`);
if (unruled.length > 0) faults.push(`${unruled.length} kinds reach a line with no family or no reader ruled for them`);
if (wordless.length > 0) faults.push(`${wordless.length} kinds ask the words table for a sentence it does not hold`);
if (!loopFound) {
  faults.push("the SDK's own read loop could not be found in its program — the bundle is built differently now");
}
if (unnamed.length > 0) faults.push(`${unnamed.length} states the SDK declares have no words here`);
if (invented.length > 0) faults.push(`${invented.length} states are named here that the SDK does not declare`);
if (wired.length > 0) faults.push(`${wired.length} states draw a word off the wire`);
if (hollow.length > 0) {
  faults.push(
    `${hollow.length} states print a field their message never carried — ${hollow.map((h) => `${h.kind}: ${h.note.text}`).join('; ')}`,
  );
}
if (silent.length > 0) faults.push(`${silent.length} states draw no line at all`);
if (misfiled.length > 0) faults.push(`${misfiled.length} states land in front of the wrong reader`);
if (unspoken.length > 0) faults.push(`${unspoken.length} sentences the SDK speaks are unrecognised here`);
if (dropped.length > 0) faults.push(`${dropped.length} sentences are watched for that the SDK no longer speaks`);
if (unfiled.length > 0) faults.push(`${unfiled.length} of the SDK's own sentences draw as ordinary answers`);
if (drawnWired.length > 0) faults.push(`${drawnWired.length} rows of the record draw a word off the wire`);
if (docStale) {
  faults.push(
    inTheDoc === null
      ? 'the doc carries no table of what every line says'
      : "the doc's table of what every line says is not the one the driver draws (TABLE=1 prints it)",
  );
}
if (wireNamed.size > 0) {
  faults.push(`${[...wireNamed.values()].reduce((n, c) => n + c, 0)} rows of the record draw their own wire name`);
}
if (hisName.stillDrawnAsHis.length > 0)
  faults.push(`${hisName.stillDrawnAsHis.length} messages the SDK wrote in their name are drawn as words they typed`);
if (pasted.length > 0)
  faults.push(`${pasted.length} lines paste in a field the SDK itself spells out as a code word`);
if (guessed.length > 0)
  faults.push(`${guessed.length} fields the table reads are in no shape the program that writes them declares`);
if (producer === null)
  faults.push(`no Claude Code to read the four undeclared shapes off; set ${NAMED} or put one on the path`);
else if (unreadable.length > 0)
  faults.push(`${unreadable.length} kinds whose shape ${producer} does not declare`);
if (onOpening !== 0) faults.push(`a chat that just opened announced its mode ${onOpening} times`);
if (afterSwitch !== 1) faults.push(`switching the mode said so ${afterSwitch} times, not once`);

console.log('');
console.log(
  `  ${mark(leaked.length === 0)} Nothing on the machine's own side reaches their screen unasked.${
    leaked.length === 0 ? '' : ` — ${leaked.map((s) => s.kind).join(', ')}`
  }`,
);
console.log(
  `  ${mark(nameless.length === 0)} All ${known.length} kinds the driver knows draw a sentence, not their own name.${
    nameless.length === 0 ? '' : ` — ${[...new Set(nameless.map((n) => n.kind))].join(', ')}`
  }`,
);
console.log(
  `  ${mark(undecided.length === 0 && unnamed.length === 0 && invented.length === 0 && unruled.length === 0 && wordless.length === 0)} Every kind and state the SDK sends is named, and every kind that draws a line is filed — ${kitKinds.length} kinds, ${everyState.length} states over ${Object.keys(WORDS).length} of them.${
    [...undecided, ...unnamed, ...invented, ...unruled, ...wordless].length === 0
      ? ''
      : ` — ${[...undecided, ...unnamed, ...invented, ...unruled, ...wordless].join(', ')}`
  }`,
);
console.log(
  `  ${mark(loopFound)} The SDK's own program is read as well as its types — ${handedOn.length} kinds its read loop hands on, ${undeclared.length} of them outside the union its own iterator declares, ${unwritten.length} named in the type file nowhere at all.${
    loopFound ? (undeclared.length === 0 ? '' : ` — ${undeclared.join(', ')}`) : ' — its read loop could not be found'
  }`,
);
console.log(
  `  ${mark(producer !== null && unreadable.length === 0 && guessed.length === 0)} Every field the table reads off a kind outside the SDK's own union is one the program that writes it declares — ${OUTSIDE_THE_TYPE_FILE.length} kinds, read out of ${producer ?? 'no Claude Code this machine could find'}.${
    producer === null
      ? ` — set ${NAMED} or put one on the path`
      : [...guessed, ...unreadable].length === 0
        ? ''
        : ` — ${[...guessed, ...unreadable].join(', ')}`
  }`,
);
console.log(
  `  ${mark(wired.length === 0 && silent.length === 0 && hollow.length === 0)} No state draws a word off the wire, a missing field, or nothing at all.${
    [...wired, ...silent, ...hollow].length === 0
      ? ''
      : ` — ${[...wired, ...silent, ...hollow].map((s) => `${s.kind}.${s.state}`).join(', ')}`
  }`,
);
console.log(
  `  ${mark(misfiled.length === 0)} Every state lands in front of the user it was ruled for.${
    misfiled.length === 0 ? '' : ` — ${misfiled.map((s) => `${s.kind}.${s.state}`).join(', ')}`
  }`,
);
console.log(
  `  ${mark(onOpening === 0 && afterSwitch === 1)} A chat that just opened announces no mode; switching it says so once. — opened ${onOpening}, switched ${afterSwitch}`,
);
console.log(
  `  ${mark(unspoken.length === 0 && dropped.length === 0 && unfiled.length === 0)} Every sentence the SDK speaks in the chat's own voice is filed by what it means.${
    [...unspoken, ...dropped, ...unfiled].length === 0 ? '' : ` — ${[...unspoken, ...dropped, ...unfiled].join(', ')}`
  }`,
);
console.log(
  `  ${mark(drawnWired.length === 0 && wireNamed.size === 0)} No row of their real record draws a wire word, however old the line is — all ${rowsAll} of them.${
    drawnWired.length === 0 && wireNamed.size === 0
      ? ''
      : ` — ${[...wiredKinds, ...wireNamed.keys()].join(', ')}`
  }`,
);
console.log(
  `  ${mark(pasted.length === 0)} No line pastes in a field the SDK itself spells out as a code word — ${codeWords.length} of them.${
    pasted.length === 0 ? '' : ` — ${pasted.map((n) => `${n.kind}.${n.field}`).join(', ')}`
  }`,
);
console.log(
  `  ${mark(hisName.stillDrawnAsHis.length === 0)} Nothing the SDK writes in their name is drawn as words they typed — ${hisName.notHis} of their ${hisName.their + hisName.notHis} messages are the SDK's.${
    hisName.stillDrawnAsHis.length === 0 ? '' : ` — ${hisName.stillDrawnAsHis.slice(0, 3).join('; ')}`
  }`,
);
console.log(
  `  ${mark(!docStale)} The record's own table says what every line says and who it is for — ${EVERY_LINE_SAYS.split('\n').length - 2} of them.${
    docStale ? ' — run with TABLE=1 and paste it into §8.2.4.1' : ''
  }`,
);
if (broke.length > 0) console.log(`  ${mark(false)} The driver threw on: ${broke.join('; ')}`);

console.log(`\n${faults.length === 0 ? 'PASS' : `FAIL — ${faults.join('; ')}`}`);
process.exit(faults.length === 0 ? 0 : 1);
