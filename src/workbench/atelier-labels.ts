/**
 * What each `atelier` command says in the chat.
 *
 * Keyed by every path in the program's own command list
 * (atelier-commands.generated.ts, from `atelier commands --json`), so a
 * command added to the program without a sentence here does not compile.
 */
import type { AtelierCommandPath } from './atelier-commands.generated.ts';
import type { RanKind } from './tool-call-summary.ts';

/** The words after a command's path, read for its objects. */
export interface AtelierArgs {
  /** Words that are not flags or flag values, in order. */
  words: string[];
  /** A flag's value. */
  flag(name: string): string | undefined;
}

export interface Label {
  /** The mark and colour, when the effect's own does not fit. */
  kind?: RanKind;
  say(args: AtelierArgs): string;
}

/** Flags that take a value, so the value is not read as an object. */
const VALUED = new Set([
  '--scope', '--description', '--type', '--body', '--body-file', '--rename', '--input', '--item',
  '--reason', '--cause', '--needs', '--text', '--note', '--row', '--col', '--batch', '--minutes',
  '--for', '--title', '--brief', '--message', '--file', '--alt', '--before', '--after',
  '--before-alt', '--after-alt', '--url', '--recipe', '--window', '--image', '--cwd', '--project', '--window-id', '--target', '--expect',
  '--name', '--new', '--summary', '--evidence', '--explanation', '--despite', '--interval', '--tool-calls', '--events',
  '--search', '--list', '--topic', '--limit', '--notes',
]);
const REDIRECTS = new Set(['<', '>', '>>', '2>', '2>&1', '&>']);

export function atelierArgs(rest: string[]): AtelierArgs {
  const words: string[] = [];
  const flags = new Map<string, string>();
  for (let at = 0; at < rest.length; at += 1) {
    const word = rest[at]!;
    if (REDIRECTS.has(word)) { at += 1; continue; }
    if (VALUED.has(word)) { flags.set(word, rest[at + 1] ?? ''); at += 1; continue; }
    if (word.startsWith('-') || word.startsWith('<') || word.startsWith('>')) continue;
    words.push(word);
  }
  return { words, flag: (name) => flags.get(name) };
}

const SHORT = 44;
function brief(text: string): string {
  return text.length > SHORT ? `${text.slice(0, SHORT - 1)}…` : text;
}

const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

/** The nth object, cut to fit, or `fallback`. */
function nth(args: AtelierArgs, at: number, fallback = ''): string {
  const word = args.words[at];
  return word ? brief(word) : fallback;
}
const task = (args: AtelierArgs) => `task #${nth(args, 0).replace(/^#/, '')}`;
const grid = (args: AtelierArgs) => `grid ${nth(args, 0)}`;
const cell = (args: AtelierArgs) => `${nth(args, 1)} × ${nth(args, 2)} in grid ${nth(args, 0)}`;
const fixed = (text: string, kind?: RanKind): Label => ({ kind, say: () => text });

export const ATELIER_LABELS: Record<AtelierCommandPath, Label> = {
  'run': fixed('Started Atelier', 'run'),
  'init': fixed('Set up Atelier for a project'),
  'where': fixed('Showed the Atelier URLs'),
  'tools': fixed('Checked dependencies'),
  '--data-dir': fixed('Read where Atelier keeps its data'),
  'help': fixed('Read the Atelier help'),
  'version': fixed('Read the Atelier version'),
  'commands': fixed('Listed the Atelier commands'),
  'hook': { kind: 'script', say: (a) => `Ran the ${nth(a, 0)} hook` },
  'service status': fixed('Checked whether Atelier starts at login', 'system'),
  'service install': fixed('Set Atelier to start at login', 'system'),
  'service uninstall': fixed('Disabled starting Atelier at login', 'system'),
  'remote status': fixed('Checked remote access', 'system'),
  'remote install': fixed('Installed remote access', 'system'),
  'sudo setup': fixed('Set up root access', 'system'),
  'sudo disable': fixed('Disabled root access', 'system'),
  'sudo enroll-code': fixed('Created a passkey setup code', 'system'),
  'sudo serve': fixed('Started the root access server', 'system'),
  'sudo approve': { say: (a) => `Approved root access ${nth(a, 0)}` },
  'sudo deny': { say: (a) => `Denied root access ${nth(a, 0)}` },
  'sudo revoke': { say: (a) => `Revoked root access ${nth(a, 0)}` },
  'sudo undo': { say: (a) => `Reverted changes from grant ${nth(a, 0)}` },
  'sudo request': fixed('Asked for root access', 'system'),
  'sudo wait': { say: (a) => `Waited for root access ${nth(a, 0)}` },
  'sudo status': { say: (a) => `Checked root access ${nth(a, 0)}` },
  'sudo list': fixed('Listed root access grants'),
  'sudo extend': { say: (a) => `Requested more permissions for grant ${nth(a, 0)}` },
  'sudo package': { kind: 'system', say: (a) => `${capital(nth(a, 0, 'change'))} ${a.words.slice(2).map(brief).join(', ') || 'packages'} as root` },
  'sudo service': { kind: 'system', say: (a) => `${capital(nth(a, 1, 'change'))} ${nth(a, 2, 'a service')} as root` },
  'sudo write': { kind: 'system', say: (a) => `Wrote ${nth(a, 1, 'a file')} as root` },
  'sudo run': { kind: 'system', say: (a) => `Ran ${a.words.slice(1).map(brief).join(' ') || 'a command'} as root` },
  'sudo log': { say: (a) => `Read the root access log of ${nth(a, 0)}` },
  'tool present widget': fixed('Presented a widget', 'agent'),
  'tool present image': fixed('Presented an image', 'agent'),
  'tool present compare': fixed('Presented an image comparison', 'agent'),
  'tool present artifact': fixed('Presented a visual artifact', 'agent'),
  'tool screen-check capture': fixed('Captured a screen check', 'test'),
  'tool screen-check check': fixed('Checked a screen', 'test'),
  'tool screen-check windows': fixed('Listed the windows a screen check can capture'),
  'tool screen-check compare': fixed('Compared two screenshots', 'test'),
  'tool chrome up': fixed('Started Chrome', 'web'),
  'tool chrome env': fixed('Showed the Chrome URL'),
  'tool chrome status': fixed('Checked Chrome'),
  'tool chrome down': fixed('Stopped Chrome', 'web'),
  'tool chrome mcp': fixed('Connected Chrome to the agent', 'web'),
  'tool skills locations': fixed('Showed library file paths'),
  'tool skills list': fixed('Listed library items'),
  'tool skills read': { say: (a) => `Read skill ${nth(a, 1, 'from the library')}` },
  'tool skills mcp': fixed('Started the library skills server', 'agent'),
  'tool memory locations': fixed('Showed memory storage paths'),
  'tool memory list': fixed('Listed memories'),
  'tool memory show': { say: (a) => `Read memory ${nth(a, 0)}` },
  'tool memory add': { say: (a) => `Saved memory ${nth(a, 0)}` },
  'tool memory edit': { say: (a) => `Changed memory ${nth(a, 0)}` },
  'tool memory remove': { say: (a) => `Removed memory ${nth(a, 0)}` },
  'tool worker start': { kind: 'agent', say: (a) => (a.flag('--title') ? `Started worker ${brief(a.flag('--title')!)}` : 'Started a worker') },
  'tool worker send': { kind: 'agent', say: (a) => `Sent worker ${nth(a, 0)} a message` },
  'tool worker cancel': { kind: 'agent', say: (a) => `Cancelled queued messages for worker ${nth(a, 0)}` },
  'tool worker list': fixed('Listed workers'),
  'tool worker read': { say: (a) => `Read worker ${nth(a, 0)}` },
  'tool worker stop': { kind: 'agent', say: (a) => `Stopped worker ${nth(a, 0)}` },
  'tool worker close': { kind: 'agent', say: (a) => `Closed worker ${nth(a, 0)}` },
  'tool ledger topic create': { say: (a) => `Created ledger topic ${nth(a, 0)}` },
  'tool ledger topic list': fixed('Listed ledger topics'),
  'tool ledger attach': { say: (a) => `Attached to ledger ${nth(a, 0)}` },
  'tool ledger detach': { say: (a) => `Detached from ledger ${nth(a, 0)}` },
  'tool ledger add': { say: (a) => `Recorded in ledger ${nth(a, 0)}` },
  'tool ledger list': { say: (a) => `Read ledger ${nth(a, 0)}` },
  'tool ledger search': { say: (a) => `Searched ledger ${nth(a, 0)}` },
  'tool ledger contest': { say: (a) => `Contested #${nth(a, 1)} in ledger ${nth(a, 0)}` },
  'tool ledger explain': { say: (a) => `Explained #${nth(a, 1)} in ledger ${nth(a, 0)}` },
  'tool ledger finish': { say: (a) => `Finished #${nth(a, 1)} in ledger ${nth(a, 0)}` },
  'tool ledger context': fixed('Read the ledger'),
  'tool ledger suggest': fixed('Looked for related ledger topics'),
  'tool ledger fields': fixed('Read the ledger entry fields'),
  'tool watcher presets': fixed('Listed watcher presets'),
  'tool watcher add': { say: (a) => `Added watcher ${nth(a, 0)}` },
  'tool watcher list': fixed('Listed watchers'),
  'tool watcher show': { say: (a) => `Read settings for watcher ${nth(a, 0)}` },
  'tool watcher set': { say: (a) => `Updated settings for watcher ${nth(a, 0)}` },
  'tool watcher pause': { say: (a) => `Paused watcher ${nth(a, 0)}` },
  'tool watcher resume': { say: (a) => `Resumed watcher ${nth(a, 0)}` },
  'tool watcher run': { kind: 'agent', say: (a) => `Ran watcher ${nth(a, 0)}` },
  'tool watcher runs': { say: (a) => `Read watcher ${nth(a, 0)}'s runs` },
  'tool watcher remove': { say: (a) => `Removed watcher ${nth(a, 0)}` },
  'tool watcher notes': fixed('Read watcher notes'),
  'tool watcher dismiss': { say: (a) => `Dismissed watcher note #${nth(a, 0)}` },
  'tool watcher preset show': { say: (a) => `Read watcher preset ${nth(a, 0)}` },
  'tool watcher preset save': fixed('Saved a watcher preset'),
  'tool watcher preset delete': { say: (a) => `Deleted watcher preset ${nth(a, 0)}` },
  'task types': { say: (a) => (a.words[0] ? `Read task type ${nth(a, 0)}` : 'Listed task types') },
  'task types create': fixed('Added a task type', 'board'),
  'task types edit': { kind: 'board', say: (a) => `Changed task type ${nth(a, 0)}` },
  'task types disable': { kind: 'board', say: (a) => `Disabled task type ${nth(a, 0)}` },
  'task types enable': { kind: 'board', say: (a) => `Enabled task type ${nth(a, 0)}` },
  'task types undo': fixed('Undid the last task type change', 'board'),
  'task create': fixed('Created a task', 'board'),
  'task propose': fixed('Proposed a task', 'board'),
  'task start': { kind: 'board', say: (a) => `Started ${task(a)}` },
  'task check': { kind: 'test', say: (a) => `Checked ${nth(a, 1)} on ${task(a)}` },
  'task block': { kind: 'board', say: (a) => `Blocked ${task(a)}` },
  'task unblock': { kind: 'board', say: (a) => `Unblocked ${task(a)}` },
  'task amend': { kind: 'board', say: (a) => `Changed the plan of ${task(a)}` },
  'task done': { kind: 'board', say: (a) => `Finished ${task(a)}` },
  'task cancel': { kind: 'board', say: (a) => `Cancelled ${task(a)}` },
  'task take': { kind: 'board', say: (a) => `Took over ${task(a)}` },
  'task note': { kind: 'board', say: (a) => `Left a note on ${task(a)}` },
  'task list': fixed('Listed tasks', 'board'),
  'task show': { kind: 'board', say: (a) => `Read ${task(a)}` },
  'grid list': fixed('Listed grids', 'board'),
  'grid show': { kind: 'board', say: (a) => (a.words.length >= 3 ? `Read ${cell(a)}` : `Read ${grid(a)}`) },
  'grid next': { kind: 'board', say: (a) => `Read the next cells of ${grid(a)}` },
  'grid template list': fixed('Listed grid templates', 'board'),
  'grid template set': { kind: 'board', say: (a) => `Saved grid template ${nth(a, 0)}` },
  'grid draft': fixed('Drafted a grid', 'board'),
  'grid checks': { kind: 'board', say: (a) => `Set the checks of ${grid(a)}` },
  'grid change': { kind: 'board', say: (a) => `Changed ${grid(a)}` },
  'grid order': { kind: 'board', say: (a) => `Set the order of ${grid(a)}` },
  'grid cases': { kind: 'board', say: (a) => `Set the cases of ${cell(a)}` },
  'grid review': { kind: 'board', say: (a) => `Reviewed the cases of ${cell(a)}` },
  'grid discover': { kind: 'board', say: (a) => `Searched for the rows of ${grid(a)}` },
  'grid prove': { kind: 'test', say: (a) => `Proved ${cell(a)}` },
  'grid verify': { kind: 'test', say: (a) => (a.words.length >= 3 ? `Verified ${cell(a)}` : `Verified ${grid(a)}`) },
  'grid na': { kind: 'board', say: (a) => `Marked ${cell(a)} N/A` },
  'grid pass': { kind: 'board', say: (a) => `Passed ${cell(a)}` },
  'grid note': { kind: 'board', say: (a) => `Left a note on ${grid(a)}` },
  'grid reopen': { kind: 'board', say: (a) => `Reopened ${cell(a)}` },
  'grid audit': { kind: 'board', say: (a) => `Read the cells to audit in ${grid(a)}` },
  'case': { kind: 'test', say: (a) => `Ran case ${nth(a, 0)}` },
  'workflow show': { say: (a) => (a.words[0] ? `Read workflow ${nth(a, 0)}` : "Read this run's workflow") },
  'workflow done': { kind: 'board', say: (a) => `Finished the stage: ${brief(a.words.join(' '))}` },
  'workflow wait': { kind: 'wait', say: (a) => `Waited for ${brief(a.flag('--for') ?? 'a check')}` },
  'workflow block': fixed('Stopped the run for your review', 'board'),
  'workflow list': fixed('Listed workflows'),
  'workflow save': fixed('Saved a workflow'),
  'workflow delete': { say: (a) => `Deleted workflow ${nth(a, 0)}` },
  'workflow start': { kind: 'run', say: (a) => `Started workflow ${nth(a, 0)}` },
  'workflow runs': fixed('Listed workflow runs'),
  'workflow stop': { kind: 'run', say: (a) => `Stopped workflow run ${nth(a, 0)}` },
  'chat list': fixed('Listed chats'),
  'chat read': { say: (a) => `Read chat ${nth(a, 0)}` },
  'chat rename': { say: (a) => `Renamed chat ${nth(a, 0)}` },
  'chat reload': fixed('Requested an agent reload', 'run'),
  'chat who': fixed('Listed the active chats'),
  'chat send': { say: (a) => `Messaged chat ${nth(a, 0)}` },
  'chat move': { say: (a) => `Asked to move this chat to ${a.flag('--new') ? `a new worktree on ${a.flag('--new')}` : nth(a, 0, 'a worktree')}` },
  'project list': fixed('Listed projects'),
  'project show': fixed('Read this project'),
  'project set': fixed('Changed this project’s settings'),
  'worktree list': fixed('Listed worktrees'),
  'worktree delete': { say: (a) => `Deleted worktree ${nth(a, 0)}` },
  'sift videos': { say: (a) => a.flag('--search') ? `Searched videos for ${brief(a.flag('--search')!)}` : 'Listed videos' },
  'sift show': { say: (a) => `Read the score of video ${nth(a, 0)}` },
  'sift transcript': { say: (a) => `Read the transcript of video ${nth(a, 0)}` },
  'sift rate': { say: (a) => `${{ like: 'Liked', dislike: 'Disliked' }[nth(a, 1)] ?? 'Removed the rating of'} video ${nth(a, 0)}` },
  'sift save': { say: (a) => `Changed whether video ${nth(a, 0)} is saved` },
  'sift score': { say: (a) => `Requested a score for video ${nth(a, 0)}` },
  'sift topic list': fixed('Listed video topics'),
  'sift topic add': { say: (a) => `Added video topic ${brief(a.words.join(' '))}` },
  'sift topic edit': { say: (a) => `Changed video topic ${brief(a.words.join(' '))}` },
  'sift topic delete': { say: (a) => `Deleted video topic ${brief(a.words.join(' '))}` },
  'sift settings show': fixed('Read the Sift settings'),
  'sift settings set': fixed('Changed the Sift settings'),
  'library list': fixed('Listed library items'),
  'library show': { say: (a) => `Read library item ${nth(a, 0)}` },
  'library save': fixed('Saved a library item'),
  'library delete': { say: (a) => `Deleted library item ${nth(a, 0)}` },
  'settings list': fixed('Listed the settings'),
  'settings get': { say: (a) => `Read the ${nth(a, 0)} settings` },
  'settings set': { say: (a) => `Changed the ${nth(a, 0)} settings` },
  'app controls': fixed('Listed the app controls'),
  'app find': fixed('Searched settings'),
  'app show': { say: (a) => `Showed the ${nth(a, 0)} control` },
  'connector list': fixed('Listed connectors'),
  'connector show': { say: (a) => `Showed connector ${nth(a, 0)}` },
  'mcp list': fixed('Listed connectors'),
  'mcp login': { say: (a) => `Showed sign-in for ${nth(a, 0)}` },
  'mcp logout': { say: (a) => `Showed sign-out for ${nth(a, 0)}` },
  'plugin list': fixed('Listed plugins'),
  'plugin find': fixed('Searched plugins'),
  'plugin show': { say: (a) => `Showed plugin ${nth(a, 0)}` },
  'plugin enable': { say: (a) => `Enabled plugin ${nth(a, 0)}` },
  'plugin disable': { say: (a) => `Disabled plugin ${nth(a, 0)}` },
};

export const BY_EFFECT: Record<string, RanKind> = { read: 'read', write: 'edit', delete: 'edit', run: 'run' };

/** Areas reached as `atelier tool AREA …` as well as `atelier AREA …`. */
const TOOL_ALIASES = new Set(['task', 'grid', 'case', 'workflow', 'chat', 'project', 'worktree', 'library', 'settings']);

/** Spellings the program takes for a listed command. */
export function canonicalAtelier(words: string[]): string[] {
  if (words[0] === 'tool' && TOOL_ALIASES.has(words[1] ?? '')) words = words.slice(1);
  if (words[0] === '--help' || words[0] === '-h') return ['help', ...words.slice(1)];
  if (words[0] === '--version' || words[0] === '-V') return ['version', ...words.slice(1)];
  if (words.length === 0) return ['run'];
  if (words.length === 1 && (words[0] === 'service' || words[0] === 'remote')) return [words[0], 'status'];
  if (words[0] === 'service' && words[1] === 'remove') return ['service', 'uninstall', ...words.slice(2)];
  return words;
}
