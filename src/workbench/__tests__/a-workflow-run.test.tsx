/**
 * Claude's dynamic workflows (the `Workflow` tool, used in ultracode) in the
 * Subagents list and in the pane opened from it: one run with phases and
 * agents, each with its own transcript.
 */
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { request } from '@/lib/api';
import { AgentView } from '@/workbench/agent-view';
import { EMPTY, foldAll, reduce, type SubagentRow } from '@/workbench/fold';
import type { ModelChoice, WbpEvent } from '@/workbench/protocol';
import { ChatModels } from '@/workbench/providers';
import { SubagentPanel } from '@/workbench/subagent-panel';

vi.mock('@/lib/api', () => ({ request: vi.fn() }));

const agent = (id: string, label: string, phase: number, extra: Record<string, unknown> = {}) => ({
  id, label, phase, model: 'claude-haiku-5-5', state: 'done', startedAt: 1, seconds: 6, tokens: 18623, calls: 1,
  doing: null, result: null, ...extra,
});
const WORKFLOW = {
  name: 'two-echoes',
  phases: [{ index: 1, title: 'Find' }, { index: 2, title: 'Verify' }],
  agents: [
    agent('agent-one', 'find callers', 1, { result: 'Found 4 callers' }),
    agent('agent-two', 'verify callers', 2, { state: 'running', tokens: 1200, calls: 3 }),
  ],
};
const run = (extra: Record<string, unknown> = {}): SubagentRow => ({
  id: 'run-1', toolCallId: 'call-1', kind: 'run', what: 'Review the render pass', agentType: 'local_workflow',
  model: null, state: 'running', startedAt: Date.now(), seconds: 9, tokens: 19823, calls: 4,
  doing: 'Verify: verify callers', result: null, relayed: [], workflow: WORKFLOW, ...extra,
}) as unknown as SubagentRow;

const PLAINLY = { split: (text: string) => [{ kind: 'text' as const, text }] };
const pane = (row: SubagentRow) => (
  <AgentView row={row} items={[]} sessionId="chat-1" controls={['stop', 'park', 'say']} mentions={PLAINLY} onClose={vi.fn()} />
);
const said = (text: string) => new Response(JSON.stringify({
  items: [{ kind: 'message', id: `m-${text}`, role: 'assistant', text, images: [], comparisons: [], widgets: [], at: '2026-12-26T09:20:31.767Z', done: true, parentId: 'agent-two' }],
  cursor: null, hasOlder: false,
}), { status: 200 });
const empty = () => new Response(JSON.stringify({ items: [], cursor: null, hasOlder: false }), { status: 200 });
/** The history requests made for one agent's transcript. */
const reads = (id: string) => vi.mocked(request).mock.calls.filter(([url]) => String(url).includes(`parent=${id}`)).length;

beforeEach(() => {
  vi.mocked(request).mockReset();
  vi.mocked(request).mockImplementation(async (url) => (String(url).includes('parent=agent-two') ? said('Checking each caller') : empty()));
});
afterEach(cleanup);

it('names a model as the chat\u2019s own list does, on the card, the run and its agents', () => {
  const models = [{ value: 'house-flash', displayName: 'House-V4.1-Flash' }] as ModelChoice[];
  const row = run({ model: 'house-flash', workflow: { ...WORKFLOW, agents: [agent('agent-one', 'find callers', 1, { model: 'house-flash' })] } });
  render(
    <ChatModels.Provider value={models}>
      <SubagentPanel items={[]} agents={[{ ...row, workflow: undefined }]} sessionId="chat-1" controls={[]} onOpen={vi.fn()} />
      {pane(row)}
    </ChatModels.Provider>,
  );
  expect(screen.getByTestId('subagent-row')).toHaveTextContent('House-V4.1-Flash');
  expect(screen.getByTestId('agent-view')).toHaveTextContent('House-V4.1-Flash');
  expect(document.body).not.toHaveTextContent('House flash');
});

describe('the card', () => {
  const card = (row: SubagentRow) => {
    render(<SubagentPanel items={[]} agents={[row]} sessionId="chat-1" controls={['stop', 'park']} onOpen={vi.fn()} />);
    return screen.getByTestId('subagent-row');
  };

  it('says workflow, not the internal task type', () => {
    const drawn = card(run());
    expect(within(drawn).getByTestId('subagent-kind')).toHaveTextContent(/^workflow$/i);
    expect(drawn).not.toHaveTextContent('local_workflow');
  });

  it('shows how many of its agents are done', () => {
    expect(card(run())).toHaveTextContent('1/2 agents');
  });

  it('has a Stop workflow button and no Run in background button', () => {
    const drawn = card(run());
    expect(within(drawn).getByRole('button', { name: 'Stop workflow' })).toBeEnabled();
    expect(within(drawn).queryByRole('button', { name: 'Run in background' })).toBeNull();
  });

  it('gives a long agent type the free width of the card', () => {
    card(run({ kind: 'subagent', agentType: 'feature-dev:code-architect', workflow: undefined }));
    const type = screen.getByTestId('subagent-agent-type');
    expect(type).toHaveTextContent('feature-dev:code-architect');
    expect(type.className, 'the agent type has a fixed maximum width').not.toMatch(/\bmax-w-/);
    // Cut short only once the card itself runs out of width.
    expect(type.className).toMatch(/\bmin-w-0\b/);
    expect(type.className).toMatch(/\btruncate\b/);
    expect(type.className).not.toMatch(/\bshrink-0\b/);
  });
});

it('both folds keep the phases and agents, live and after a reload', () => {
  const at = '2026-12-26T09:20:25.906Z';
  const events = [
    { type: 'agent.started', agentId: 'run-1', toolCallId: 'call-1', kind: 'run', what: 'Review', agentType: 'workflow', model: null },
    { type: 'agent.progress', agentId: 'run-1', seconds: 6, tokens: 18623, calls: 1, workflow: WORKFLOW },
    // A report without them leaves them as they were.
    { type: 'agent.progress', agentId: 'run-1', seconds: 9, tokens: 19823, calls: 4 },
    { type: 'agent.finished', agentId: 'run-1', state: 'done', seconds: 0, tokens: 0, calls: 0, model: null, result: 'Done' },
  ].map((event, i) => ({ ...event, seq: i + 1, sessionId: 'chat-1', at })) as unknown as WbpEvent[];
  for (const view of [events.reduce(reduce, EMPTY), foldAll(events)]) {
    const [row] = view.agents as (SubagentRow & { workflow?: typeof WORKFLOW })[];
    expect(row!.workflow?.agents.map((a) => a.label)).toEqual(['find callers', 'verify callers']);
    expect(row!.state).toBe('done');
  }
});

describe('the pane', () => {
  it('lists the agents under their phases, with state and tokens', async () => {
    render(pane(run()));
    const phase = (name: string) => screen.getByRole('list', { name });
    expect(within(phase('Find')).getByText('find callers')).toBeInTheDocument();
    expect(within(phase('Find')).getByRole('listitem')).toHaveTextContent(/done/i);
    expect(within(phase('Find')).getByRole('listitem')).toHaveTextContent('19k');
    expect(within(phase('Verify')).getByRole('listitem')).toHaveTextContent(/running|working/i);
  });

  it('draws the agents with the card used for subagents', () => {
    render(pane(run()));
    const cards = screen.getAllByTestId('agent-card');
    expect(cards).toHaveLength(2);
    for (const drawn of cards) expect(drawn.querySelector('[data-slot="agent-card-state"]')).toBeTruthy();
  });

  it('has no message box, since a workflow takes no messages', () => {
    render(pane(run()));
    expect(screen.getAllByTestId('agent-card')).toHaveLength(2);
    expect(screen.queryByTestId('agent-view-relay')).toBeNull();
  });

  it('opens an agent transcript, and goes back to the workflow', async () => {
    render(pane(run()));
    const open = screen.getByRole('button', { name: 'Open verify callers' });
    open.focus();
    expect(open).toHaveFocus();
    fireEvent.click(open);
    expect(await screen.findByText('Checking each caller')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Back to workflow' }));
    expect(screen.getByRole('button', { name: 'Open find callers' })).toBeInTheDocument();
    expect(screen.queryByText('Checking each caller')).toBeNull();
  });

  it('reads an open agent transcript again as the agent works', async () => {
    const { rerender } = render(pane(run()));
    fireEvent.click(screen.getByRole('button', { name: 'Open verify callers' }));
    await screen.findByText('Checking each caller');
    const before = reads('agent-two');
    vi.mocked(request).mockImplementation(async () => said('All four hold'));
    const [first, second] = WORKFLOW.agents;
    act(() => rerender(pane(run({ workflow: { ...WORKFLOW, agents: [first, { ...second, calls: 4 }] } }))));
    expect(await screen.findByText('All four hold')).toBeInTheDocument();
    await waitFor(() => expect(reads('agent-two')).toBe(before + 1));
  });

  it('shows the last message of an agent, which is written just after it is reported done', async () => {
    const { rerender } = render(pane(run()));
    fireEvent.click(screen.getByRole('button', { name: 'Open verify callers' }));
    await screen.findByText('Checking each caller');
    const before = reads('agent-two');
    const [first, second] = WORKFLOW.agents;
    act(() => rerender(pane(run({ workflow: { ...WORKFLOW, agents: [first, { ...second, state: 'done' }] } }))));
    await waitFor(() => expect(reads('agent-two')).toBe(before + 1));
    vi.mocked(request).mockImplementation(async () => said('All four hold'));
    expect(await screen.findByText('All four hold', undefined, { timeout: 3000 })).toBeInTheDocument();
  });

  it('shows an agent still running when the workflow was stopped as stopped', () => {
    render(pane(run({ state: 'stopped' })));
    expect(within(screen.getByRole('list', { name: 'Verify' })).getByRole('listitem')).toHaveTextContent(/stopped/i);
  });

  it('says so when it has no agents yet, or a transcript fails to load', async () => {
    const { unmount } = render(pane(run({ workflow: { ...WORKFLOW, agents: [] } })));
    expect(screen.getByText('No agents yet')).toBeInTheDocument();
    unmount();
    vi.mocked(request).mockImplementation(async () => new Response('', { status: 503 }));
    render(pane(run()));
    fireEvent.click(screen.getByRole('button', { name: 'Open verify callers' }));
    expect(await screen.findByTestId('agent-view-history-error')).toBeInTheDocument();
  });
});
