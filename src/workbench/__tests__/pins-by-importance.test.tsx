/**
 * Whatever needs the user is pinned above the composer because of how
 * important it says it is, never because of what it is.
 *
 * `server/tests/fixtures/pins.json` has one item of every kind, as the server
 * hands it over, with the importance rule and the answers each must offer. The
 * server is held to the same file (server/tests/it/pins_by_importance.rs), so
 * a kind added on one side alone fails here or there.
 */
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { makeTask } from '@/workbench/tasks/__tests__/fixtures';
import type { Waiting } from '@/workbench/waiting';

import contract from '../../../server/tests/fixtures/pins.json';

const sent = vi.fn();
const taskAct = vi.fn();
const answerProposal = vi.fn();
let grantState = 'waiting';
vi.mock('@/lib/api', async (original) => ({
  ...(await original<typeof import('@/lib/api')>()),
  request: async (path: string, init?: RequestInit) => (path === '/api/workbench/command'
    ? fetch(path, init)
    : ({ ok: true, status: 200, json: async () => [] }) as unknown as Response),
  tasks: {
    list: vi.fn(async () => []), get: vi.fn(),
    act: (...args: unknown[]) => taskAct(...args),
    answerProposal: (...args: unknown[]) => answerProposal(...args),
  },
}));

beforeEach(() => {
  grantState = 'waiting';
  sent.mockReset();
  taskAct.mockReset().mockResolvedValue({ task: makeTask({ number: 11 }) });
  answerProposal.mockReset().mockResolvedValue({ proposal: { status: 'created' }, task: null });
  // Chat and root access commands all go to one address.
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    const body = init?.body ? JSON.parse(String(init.body)) : {};
    sent(body);
    const grant = {
      id: 'g1', title: 'Fix audio', why: 'it crashes', minutes: 60, scope: 'listed', rollback: 'undo', state: grantState, challenge: 'Y2g',
      packages: { install: ['pipewire'], reinstall: [], remove: [] }, services: [], files: [], added: null, changes: [],
      endsAt: grantState === 'approved' ? new Date(Date.now() + 45 * 60_000).toISOString() : null,
    };
    return new Response(JSON.stringify(body.type === 'sudo.status' ? grant : {}), { status: 200, headers: { 'content-type': 'application/json' } });
  }));
});
afterEach(() => vi.unstubAllGlobals());

type Importance = keyof typeof contract.importance;
type Row = Omit<(typeof contract.items)[number], 'importance'> & { importance: Importance };
const ROWS = contract.items as unknown as Row[];

/** An item as the server sends it: what it is, its importance, and where that shows it. */
function sentItem(over: Partial<Row> & { importance: Importance }): Waiting {
  const { answers: _answers, ...row } = { answers: [], ...over };
  return {
    projectId: 'p1', sessionId: 's1', task: null, proposal: null, grid: null, row: null, col: null, short: row.says, since: 1,
    ...row, shows: contract.importance[row.importance],
  } as unknown as Waiting;
}
const of = (kind: string, importance?: Importance) => ROWS.find((row) => row.kind === kind && (!importance || row.importance === importance))!;

const TASKS = new Map([
  [11, makeTask({ number: 11, status: 'review', sessionId: 's1' })],
  [15, makeTask({ number: 15, status: 'in_progress', sessionId: 's1', mergePermission: { id: 'request-1', branch: 'a-long-release-branch-name-that-has-to-wrap' } })],
]);

async function pins(...items: Waiting[]) {
  const { WaitingBar } = await import('@/workbench/waiting-bar');
  return render(<WaitingBar items={items} tasks={TASKS} onOpenTask={vi.fn()} />);
}
const lines = () => screen.queryAllByTestId('waiting-line');
const said = () => lines().map((l) => within(l).getByTestId('waiting-line-says').textContent);

it('pins by importance alone, whatever the kind', async () => {
  const strange = (importance: Importance) => sentItem({ key: `new:${importance}`, kind: 'added-next-year', importance, title: 'x', says: `${importance} thing` });
  await pins(strange('low'), strange('ongoing'));
  expect(said(), 'an item is pinned, or not, for some other reason than its importance').toEqual(['ongoing thing']);
});

it('puts what stops an agent first', async () => {
  await pins(sentItem(of('review')), sentItem(of('proposal')));
  expect(said(), 'a blocking item is not first').toEqual(['Proposal: Search filters', '#11 is ready for review']);
});

for (const row of ROWS) {
  it(`offers every answer to ${row.kind} (${row.importance}) in its pin`, async () => {
    grantState = row.importance === 'ongoing' ? 'approved' : 'waiting';
    await pins(sentItem(row));
    expect(said()).toEqual([row.says]);
    const pin = lines()[0]!;
    // A pin whose answers take more than a line starts folded; they are one click away.
    const fold = within(pin).queryByRole('button', { expanded: false, name: new RegExp(row.says.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) });
    if (fold) fireEvent.click(fold);
    for (const name of row.answers) {
      await waitFor(() => expect(within(pin).queryByRole('button', { name }), `${row.kind} is pinned without ${name}`).not.toBeNull());
    }
  });
}

it('answers a tool permission from its pin', async () => {
  await pins(sentItem(of('permission')));
  const allow = within(lines()[0]!).queryByRole('button', { name: 'Allow once' });
  expect(allow, 'the pin has no Allow once').not.toBeNull();
  fireEvent.click(allow!);
  await waitFor(() => expect(sent).toHaveBeenCalledWith(expect.objectContaining({ type: 'ask.answer', sessionId: 's1', askId: 'ask-1', optionId: 'allow-once' })));
});

it('answers a merge permission request from its pin', async () => {
  await pins(sentItem(of('merge')));
  const allow = within(lines()[0]!).queryByRole('button', { name: 'Allow merge' });
  expect(allow, 'the pin has no Allow merge').not.toBeNull();
  fireEvent.click(allow!);
  await waitFor(() => expect(taskAct).toHaveBeenCalledWith('p1', 15, 'approve_merge', { requestId: 'request-1' }));
});

// `@merge` in a chat without a task asks the same thing, so it has the same answers.
for (const [name, allow] of [['Allow merge', true], ['Deny', false]] as const) {
  it(`answers a chat's own merge request with ${name}`, async () => {
    await pins(sentItem(ROWS.find((row) => row.key === 'merge:s1:request-2')!));
    const pin = lines()[0]!;
    const button = within(pin).queryByRole('button', { name });
    expect(button, `the chat's merge request has no ${name}`).not.toBeNull();
    button!.focus();
    expect(button).toHaveFocus();
    expect(within(pin).getByRole('button', { name: 'Allow merge' })).toHaveAccessibleDescription(/main has uncommitted changes/);
    fireEvent.click(button!);
    await waitFor(() => expect(sent).toHaveBeenCalledWith(expect.objectContaining({ type: 'merge.answer', sessionId: 's1', requestId: 'request-2', allow })));
  });
}

it('reaches every answer with the keyboard', async () => {
  await pins(sentItem(of('merge')), sentItem(of('permission')));
  for (const name of ['Allow merge', 'Allow once', 'Reject']) {
    const button = screen.queryByRole('button', { name });
    expect(button, `${name} cannot be reached`).not.toBeNull();
    button!.focus();
    expect(button).toHaveFocus();
  }
  expect(screen.getByRole('button', { name: 'Allow merge' })).toHaveAccessibleDescription(/has uncommitted changes/);
});

it('lets a long pin wrap on a phone', async () => {
  await pins(sentItem(of('merge')));
  const pin = lines()[0]!;
  const allow = within(pin).queryByRole('button', { name: 'Allow merge' });
  expect(allow, 'the pin has no Allow merge').not.toBeNull();
  // A box that may not shrink pushes a long sentence past the screen's edge.
  for (let box = allow!.closest('[data-testid="task-actions"]')!.parentElement!; box !== pin; box = box.parentElement!) {
    expect(box.className).not.toMatch(/shrink-0/);
  }
});

it('still pins an item whose details are not loaded yet', async () => {
  const { WaitingBar } = await import('@/workbench/waiting-bar');
  render(<WaitingBar items={[sentItem(of('merge')), sentItem({ ...of('root-access'), importance: 'low' })]} tasks={new Map()} onOpenTask={vi.fn()} />);
  expect(said(), 'only the pinned item is drawn, without its answers').toEqual(['#15 needs permission to merge']);
  expect(within(lines()[0]!).getByTestId('waiting-open')).toBeInTheDocument();
});

it('counts for the chat’s badge and the project only what its importance counts', async () => {
  const { badgeWord, countsByProject } = await import('@/workbench/waiting');
  const live = sentItem(of('root-access', 'ongoing'));
  expect(badgeWord([live]), 'something the user need not answer asks for input').toBeNull();
  expect(countsByProject([live, sentItem(of('review'))]).get('p1')).toBe(1);
});

it('draws every pin, and every card with the user’s answers, through one place', () => {
  const files = readdirSync('src', { recursive: true }).map(String).filter((file) => file.endsWith('.tsx') && !file.includes('__tests__'));
  const using = (pattern: RegExp) => files.filter((file) => pattern.test(readFileSync(join('src', file), 'utf8'))).sort();
  expect(using(/<RootAccessBar\b/), 'root access still has a bar of its own').toEqual([]);
  expect(using(/<WaitingBar\b/)).toEqual(['workbench/chat-tab.tsx']);
  expect(using(/<(PermissionCard|QuestionCard|PlanProposalCard|RootGrantDetails|ProposalActions)\b/), 'a card with answers is drawn outside the one place').toEqual(['workbench/decisions.tsx']);
});

// A pin whose answers take more than a line (a question's options, a plan, what
// a root grant covers) starts folded to the line that says what it asks. Open,
// a few of them filled the chat on a phone and left nothing of it to read.
for (const [kind, importance] of [['question', 'blocking'], ['plan', 'blocking'], ['root-access', 'blocking']] as const) {
  it(`starts folded: a ${kind} pin shows one line until it is opened`, async () => {
    const row = of(kind, importance);
    await pins(sentItem(row));
    const pin = lines()[0]!;
    const fold = await within(pin).findByRole('button', { name: new RegExp(row.says) });
    expect(fold, `the ${kind} pin is open before the user opens it`).toHaveAttribute('aria-expanded', 'false');
    for (const name of row.answers) {
      expect(within(pin).queryByRole('button', { name }), `${name} shows while the ${kind} pin is folded`).toBeNull();
    }
    fireEvent.click(fold);
    expect(fold).toHaveAttribute('aria-expanded', 'true');
    for (const name of row.answers) {
      await waitFor(() => expect(within(pin).queryByRole('button', { name }), `the opened ${kind} pin has no ${name}`).not.toBeNull());
    }
  });
}

it('starts folded: a long question stays within two lines, and opens from the keyboard', async () => {
  const says = `Which of these ${'very '.repeat(80)}long options should the migration use?`;
  await pins(sentItem({ ...of('question'), says }));
  const pin = lines()[0]!;
  const fold = within(pin).getByRole('button', { name: /Which of these/ });
  expect(fold, 'the long question opens on its own').toHaveAttribute('aria-expanded', 'false');
  expect(within(fold).getByTestId('waiting-line-says').className).toMatch(/line-clamp-2/);
  fold.focus();
  expect(fold).toHaveFocus();
  fireEvent.click(fold);
  expect(fold).toHaveAttribute('aria-expanded', 'true');
});
