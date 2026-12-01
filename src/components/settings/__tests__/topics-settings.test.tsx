/**
 * Project settings > Topics: the project's ledger topics with their counts;
 * a new topic takes its ID from its name; one opens to show its ledger and
 * can be renamed. Merge and delete are proved end to end in
 * tests/e2e/topics-settings.spec.ts, and on the server in tests/it/ledger.rs.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { TopicsSettings, type LedgerTopic } from '@/components/settings/topics-settings';

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }) }));

// A stand-in for the app's ledger route, keeping topics as the server does.
let topics: LedgerTopic[] = [];
let asks: Record<string, unknown>[] = [];

vi.mock('@/lib/api', () => ({
  request: async (_path: string, init: { body: string }) => {
    const ask = JSON.parse(init.body);
    asks.push(ask);
    if (ask.action === 'topic.create') topics.push({ slug: ask.slug, name: ask.name, summary: ask.summary, entries: 0, chats: 0 });
    if (ask.action === 'topic.update') {
      topics = topics.map((t) => (t.slug === ask.topic ? { ...t, slug: ask.slug, name: ask.name, summary: ask.summary } : t));
    }
    const entries = ask.action === 'list'
      ? [{ id: 1, type: 'tried', status: 'settled', title: 'Cache the BVH in a flat array', chat: 'c1', chatTitle: 'BVH work', review: false }]
      : [];
    return new Response(JSON.stringify({ ok: true, topics, entries }), { status: 200 });
  },
}));

beforeEach(() => {
  topics = [{ slug: 'path-tracer-scale', name: 'Path tracer scale', summary: '', entries: 24, chats: 1 }];
  asks = [];
});
afterEach(cleanup);

it('lists each topic with how many entries and chats it has', async () => {
  render(<TopicsSettings projectId="p1" />);
  const row = await screen.findByTestId('topic-row-path-tracer-scale');
  expect(row.textContent).toContain('Path tracer scale');
  expect(row.textContent).toContain('24 entries · 1 chat');
});

it('creates a topic whose ID follows its name, as the owner', async () => {
  render(<TopicsSettings projectId="p1" />);
  fireEvent.click(await screen.findByRole('button', { name: /New topic/ }));
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Physics engine' } });
  expect((screen.getByLabelText('ID') as HTMLInputElement).value).toBe('physics-engine');
  fireEvent.click(screen.getByRole('button', { name: 'Create' }));
  await waitFor(() => expect(asks.some((a) => a.action === 'topic.create')).toBe(true));
  expect(asks.find((a) => a.action === 'topic.create')).toMatchObject({ actor: 'owner', project: 'p1', slug: 'physics-engine', name: 'Physics engine' });
});

it('opens a topic to its ledger and renames it', async () => {
  render(<TopicsSettings projectId="p1" />);
  fireEvent.click(await screen.findByRole('button', { name: /Path tracer scale/ }));
  const ledger = await screen.findByRole('region', { name: 'Ledger' });
  await within(ledger).findByText('Cache the BVH in a flat array');
  expect(within(ledger).getByText('BVH work')).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Path tracer' } });
  fireEvent.change(screen.getByLabelText('ID'), { target: { value: 'path-tracer' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(asks.some((a) => a.action === 'topic.update')).toBe(true));
  expect(asks.find((a) => a.action === 'topic.update')).toMatchObject({ actor: 'owner', topic: 'path-tracer-scale', slug: 'path-tracer', name: 'Path tracer' });
});
