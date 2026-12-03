/**
 * One task in each state the card draws, shared by the card's layout tests
 * and the browser spec that measures it at phone and desktop widths.
 */
import type { Task, TaskEvent, TaskProposal } from '@/workbench/tasks/types';

const check = (name: string, command: string) => ({
  name, command, kind: 'benchmark', given: 'a chat with 20,000 saved events', when: 'it is opened', then: 'at most 16 pages are read',
  red: 'FAILED', files: ['server/tests/open_chat.rs'],
});

const target = (id: string, name: string, baseline: number, goal: number) => ({
  id, name, metric: name, unit: 'pages', baseline, target: goal, how_measured: 'median of 5 runs', environment: 'this machine',
  checks: [check(id, `cargo test -p server ${id}`)],
});

export const LONG_PATH = 'server/src/workbench/some/really/deeply/nested/folder/structure/that/keeps/going/store_with_a_long_name.rs';

const plan = {
  targets: [
    target('old_chat', 'Pages read to open an old chat', 320, 16),
    target('any_chat', 'Pages read to open any chat', 37, 16),
    target('git_runs', 'git processes for a Git panel on a folder with a broken .git', 120, 2),
    target('list_reads', 'Project chat list reads (and their git runs) while chats work', 11, 2),
  ],
  requirements: [
    { id: 'measured', text: 'Measured over several runs after a warm-up, on the same machine and build, before and after', checks: [check('measured', 'npm run bench')] },
    { id: 'same', text: 'Results are the same as before: tests pass, or outputs are compared', checks: [check('same_a', 'npm test'), check('same_b', 'cargo test'), check('same_c', 'npx tsc')] },
  ],
};

const decisions = {
  optimization: 'The work makes opening a chat and idling cheaper, measured before and after.',
  bug: 'Nothing is wrong; it is slow.',
  feature: 'Nothing new is added.',
};

const files = ['server/src/workbench/store.rs', 'server/src/routes/git_watch.rs', 'src/workbench/workers-section.tsx', 'src/workbench/notifications.ts'];

const passed = { command: 'x', exit: 0, passed: true, outputTail: '', value: 12, phase: 'done' };
const runs = Object.fromEntries(
  [...plan.targets.map((t) => [t.id, { [t.id]: passed }]), ['measured', { measured: passed }], ['same', { same_a: passed, same_b: passed, same_c: passed }]],
);

const base = {
  projectId: 'p1', sessionId: 's1', sessionTitle: 'Speed up chats', createdBy: 's1', unmetCriteria: false, blocked: null, cancelReason: null,
  pendingAmend: null, createdAt: 1, updatedAt: 2, startedAt: 1, finishedAt: null, checked: true, notes: [] as Task['notes'],
} as const;

const WHY = 'Opening a long chat replays every settings and status update it ever saved (0.3–14.5 s here); an idle app starts git ~120 times a minute and rereads lists on every working step, in every window.';

/** Finished and waiting for the user, with four check files changed since they approved. */
export const review: Task = {
  ...base,
  number: 82,
  type: 'optimization',
  title: 'Opening a chat and leaving the app idle cost the same however long chats have run and however many windows are open',
  why: WHY,
  status: 'review',
  decisions,
  plan,
  result: {
    method: 'median of 5 runs after a warm-up',
    targets: [
      { id: 'old_chat', before: 320, after: 12, runs: 5 },
      { id: 'any_chat', before: 37, after: 11, runs: 5 },
      { id: 'git_runs', before: 120, after: 1, runs: 5 },
      { id: 'list_reads', before: 11, after: 1, runs: 5 },
    ],
    summary: 'Opening a chat now reads 12 pages for a long chat (was 320) and 11 for a new one (was 37).',
    commits: ['d98adb78', '036d77c9', 'f8f11e11'],
  },
  finishedAt: 3,
  merged: true,
  checkRuns: runs,
  checkMet: Object.fromEntries(Object.keys(runs).map((id) => [id, true])),
  checkFlags: files.map((path) => ({ kind: 'check-file-changed', text: `${path} changed since the user approved the checks`, path })),
};

/** Half way: three items met, one being worked on. */
export const inProgress: Task = {
  ...base,
  number: 83,
  type: 'optimization',
  title: review.title,
  why: WHY,
  status: 'in_progress',
  decisions,
  plan,
  result: null,
  checkRuns: { old_chat: { old_chat: passed }, any_chat: { any_chat: passed }, git_runs: { git_runs: passed } },
  checkMet: { old_chat: true, any_chat: true, git_runs: true },
};

/** Long words everywhere, no commits, no result and a blocker. */
export const blocked: Task = {
  ...base,
  number: 84,
  type: 'optimization',
  title: `A title with a long unbroken word ${'Supercalifragilistic'.repeat(6)} and more words after it`,
  why: `${WHY} ${WHY}`,
  status: 'blocked',
  decisions,
  plan: { ...plan, targets: [{ ...plan.targets[0]!, name: `Pages read for ${LONG_PATH}` }, ...plan.targets.slice(1)] },
  result: null,
  blocked: { cause: `The bench machine is busy running ${LONG_PATH}`, needed_to_resume: 'A free bench machine' },
  checkFlags: [{ kind: 'check-file-changed', text: `${LONG_PATH} changed since the user approved the checks`, path: LONG_PATH }],
};

export const cancelled: Task = { ...base, number: 85, type: 'optimization', title: 'An old idea', why: 'Not needed now', status: 'cancelled', decisions, plan, result: null, cancelReason: 'Done another way' };

export const proposal: TaskProposal = {
  projectId: 'p1', id: 7, sessionId: 's1', type: 'optimization', title: review.title, why: WHY, plan, decisions, status: 'pending',
  taskNumber: null, createdAt: 1, decidedAt: null,
};

/** The review task's history: created, started, six items checked, then done. */
export const reviewEvents: TaskEvent[] = [
  { seq: 1, at: Date.UTC(2026, 11, 1, 11, 18), kind: 'created', sessionId: null, actor: 'owner', payload: {} },
  { seq: 2, at: Date.UTC(2026, 11, 1, 11, 20), kind: 'started', sessionId: 's1', actor: 'agent', payload: {} },
  ...['old_chat', 'any_chat', 'git_runs', 'list_reads', 'measured', 'same'].map((item, index) => ({
    seq: 3 + index, at: Date.UTC(2026, 11, 1, 14, 5 + index), kind: 'checked', sessionId: 's1', actor: 'agent' as const, payload: { item },
  })),
  { seq: 9, at: Date.UTC(2026, 11, 1, 16, 42), kind: 'submitted', sessionId: 's1', actor: 'agent', payload: {} },
];

export const ALL_TASKS: Task[] = [review, inProgress, blocked, cancelled];
