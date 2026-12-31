/**
 * How rows shared by many screens arrange themselves on a phone. jsdom has no
 * layout, so these read the structure; tests/e2e/phone-layout.spec.ts measures
 * the same rows in Chrome.
 */
import { readFileSync } from 'node:fs';

import { cleanup, render, screen, within } from '@testing-library/react';
import { Library } from 'lucide-react';
import ts from 'typescript';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { ListRow } from '@/components/settings/library-list';
import { SettingRow } from '@/components/settings/section';
import { TaskTypesSettings } from '@/components/settings/task-types-settings';
import { Input } from '@/components/ui/input';
import { ProviderUpdateRow } from '@/workbench/provider-updates';
import { makeTask } from '@/workbench/tasks/__tests__/fixtures';
import { CompactPlan, TaskCard } from '@/workbench/tasks/task-card';

vi.mock('@/workbench/live', async (original) => ({ ...(await original<typeof import('@/workbench/live')>()), useLiveSessions: () => [] }));
vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  usePathname: () => '/project',
}));

const types = { types: [{ name: 'bug', code: true, review: false, custom: false, description: 'Repair behaviour that is wrong', plan: '', result: '', items: [] }], off: [] };
beforeEach(() => void vi.stubGlobal('fetch', async () => Response.json(types)));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it('setting row: a control that wraps begins under the label, not under the icon', () => {
  render(<SettingRow label="Search interval" icon={<Library data-testid="icon" />} data-testid="row"><button type="button">Hourly</button></SettingRow>);
  const row = screen.getByTestId('row');
  const wraps = screen.getByRole('button').parentElement!.parentElement!;
  expect(wraps, 'the label and the control share a box').toContainElement(screen.getByText('Search interval'));
  expect(wraps, 'the icon is outside that box').not.toContainElement(screen.getByTestId('icon'));
  expect(wraps).toHaveClass('flex-wrap');
  expect(row).not.toHaveClass('flex-wrap');
});

it('setting row: a stacked control begins under the label too', () => {
  render(<SettingRow stack label="Theme" icon={<Library data-testid="icon" />}><button type="button">Dark</button></SettingRow>);
  const box = screen.getByRole('button').parentElement!.parentElement!;
  expect(box).toContainElement(screen.getByText('Theme'));
  expect(box).not.toContainElement(screen.getByTestId('icon'));
});

it('list row: the line under the name has two lines on a phone', () => {
  render(<ul><ListRow title="Reviewer" subtitle="Guard · turn end · every 5 min · every 20 tool calls" tone="good" stateLabel="Built in" selected={false} onSelect={() => {}} icon={<Library />} /></ul>);
  expect(screen.getByText(/^Guard/)).toHaveClass('line-clamp-2', 'sm:line-clamp-1');
});

it('task type row: the description is below the name on a phone', async () => {
  render(<TaskTypesSettings projectId="p1" />);
  const row = await screen.findByTestId('task-type-row');
  expect(within(row).getByText('Repair behaviour that is wrong')).toHaveClass('max-sm:basis-full');
});

it('input: a placeholder that does not fit ends with an ellipsis', () => {
  render(<Input aria-label="Search" placeholder="Search videos, creators and topics" />);
  expect(screen.getByRole('textbox')).toHaveClass('placeholder:text-ellipsis');
});

it('dependencies: an up-to-date tool does not repeat the version of its row', () => {
  render(<ProviderUpdateRow row={{ provider: 'one', name: 'One CLI', tool: 'one', found: true, installed: '0.5.0', latest: '0.5.0', updateAvailable: false, skippedVersion: null, error: null, run: { phase: 'idle', version: null, failed: null } }} onUpdate={() => {}} onSkip={() => {}} />);
  expect(screen.getByText(/^Up to date/)).toHaveTextContent(/^Up to date$/);
});

const long = 'The settings menu opens from the header button on every screen of the application';
it('task card: a long plan item stays on the line of its icon', () => {
  render(<CompactPlan task={makeTask({ plan: { outcome: 'One menu', criteria: [{ id: 'one', text: long }] } })} />);
  expect(within(screen.getByTestId('task-plan-item')).getByText(long)).toHaveClass('flex-1', 'basis-0', 'truncate');
});

it('task card: the measured targets are a list on a phone, with a name for each number', () => {
  const target = { id: 'load', name: 'Board load', metric: 'p50', unit: 'ms', baseline: 900, target: 400, how_measured: 'bench', environment: 'laptop' };
  render(<TaskCard task={makeTask({ type: 'optimization', status: 'done', plan: { targets: [target] }, result: { summary: 'Cached', method: 'Bench', targets: [{ id: 'load', before: 900, after: 350, runs: 10, why_faster: 'The index is cached' }], commits: [] } })} />);
  const row = within(screen.getByTestId('task-result')).getByTestId('optimization-row');
  expect(row).toHaveClass('max-sm:grid');
  for (const [name, value] of [['Before', '900 ms'], ['After', '350 ms'], ['Goal', '400 ms']]) {
    expect(within(row).getByText(value).closest('td')).toHaveAttribute('data-label', name);
  }
});

it('repository: the frontend build does not read the copies in server/target', () => {
  // The file has comments, which JSON.parse refuses.
  expect(ts.parseConfigFileTextToJson('tsconfig.json', readFileSync('tsconfig.json', 'utf8')).config.exclude).toContain('server/target');
});
