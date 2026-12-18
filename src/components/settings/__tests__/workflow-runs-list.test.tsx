/**
 * A workflow's Runs box: collapsed it shows the five newest runs and offers
 * the rest; filters by status, stage and a search narrow the list first.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { RunsList, type WorkflowRun } from '@/components/settings/workflow-runs';
import type { Workflow } from '@/components/settings/workflows-settings';

vi.mock('next/link', () => ({ default: ({ children, href }: { children: React.ReactNode; href: string }) => <a href={href}>{children}</a> }));
vi.mock('@/lib/api', () => ({ request: async () => new Response('{}', { status: 200 }) }));

afterEach(cleanup);

const workflow = {
  id: 'ticket',
  name: 'Ticket',
  stages: [{ id: 'build', name: 'Build' }, { id: 'review', name: 'Review' }],
} as unknown as Workflow;

const STATUSES: WorkflowRun['status'][] = ['running', 'needs_owner', 'done', 'stopped', 'queued', 'waiting'];

/** Twelve runs, newest first as the server sends them: KEY-12 down to KEY-1. */
function runs(): WorkflowRun[] {
  return Array.from({ length: 12 }, (_, i) => {
    const n = 12 - i;
    return {
      id: `r${n}`,
      workflow: 'ticket',
      item: { identifier: `KEY-${n}`, title: n === 3 ? 'Fix the login redirect' : `Ticket ${n}` },
      stage: n % 2 ? 'build' : 'review',
      status: STATUSES[n % STATUSES.length],
    };
  });
}

const shown = () => screen.queryAllByTestId('workflow-run').map((row) => row.textContent?.match(/KEY-\d+/)?.[0]);

function show() {
  render(<RunsList runs={runs()} workflow={workflow} projectId="p1" onChanged={() => {}} />);
}

async function choose(filter: string, option: string) {
  fireEvent.click(screen.getByRole('combobox', { name: filter }));
  fireEvent.click(await screen.findByRole('option', { name: option }));
}

it('shows only the five newest runs while collapsed', () => {
  show();
  expect(shown()).toEqual(['KEY-12', 'KEY-11', 'KEY-10', 'KEY-9', 'KEY-8']);
  expect(screen.getByRole('button', { name: 'Show all 12 runs' })).toBeInTheDocument();
});

it('expands to every run and collapses back', () => {
  show();
  fireEvent.click(screen.getByRole('button', { name: 'Show all 12 runs' }));
  expect(shown()).toHaveLength(12);
  fireEvent.click(screen.getByRole('button', { name: 'Show fewer' }));
  expect(shown()).toHaveLength(5);
});

it('filters by status', async () => {
  show();
  await choose('Status', 'Needs you');
  // needs_owner is STATUSES[1]: KEY-7 and KEY-1.
  expect(shown()).toEqual(['KEY-7', 'KEY-1']);
  expect(screen.queryByRole('button', { name: /Show all/ })).not.toBeInTheDocument();
});

it('filters by stage', async () => {
  show();
  await choose('Stage', 'Review');
  fireEvent.click(screen.getByRole('button', { name: 'Show all 6 runs' }));
  expect(shown()).toEqual(['KEY-12', 'KEY-10', 'KEY-8', 'KEY-6', 'KEY-4', 'KEY-2']);
});

it('filters by a search of the item key and title', () => {
  show();
  fireEvent.change(screen.getByRole('textbox', { name: 'Search runs' }), { target: { value: 'login' } });
  expect(shown()).toEqual(['KEY-3']);
});

it('says when no run matches the filters', () => {
  show();
  fireEvent.change(screen.getByRole('textbox', { name: 'Search runs' }), { target: { value: 'nothing like this' } });
  expect(shown()).toEqual([]);
  expect(within(screen.getByTestId('workflow-runs')).getByText('No runs match')).toBeInTheDocument();
});
