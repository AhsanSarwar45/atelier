/**
 * The screens, for two providers nothing in this folder has heard of.
 *
 * The server describes each provider once, in `providers.list`, and a screen
 * draws what that says. "Made Up" can do most things; "Bare" can only chat.
 * The server's own test compares its answer with the same file
 * (server/tests/it/made_up_provider.rs), so the two sides cannot drift.
 */
import type { ComponentProps, ComponentType } from 'react';

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { tagged } from './tagged';
import described from '../../../server/tests/fixtures/made-up/provider.json';


vi.mock('@/workbench/globals', () => ({ WorkbenchStatus: () => null }));
let address = '';
vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(address),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
}));

/** Names that may reach a screen only through the server's answer. */
const NAMES_OF_REAL_PROVIDERS = /Claude|ChatGPT|Codex|Local models|Gemini|Antigravity|DeepSeek/;

const WINDOWS = [
  { key: 'today', label: 'Today', percent: 40, resetsAt: null, severity: 'normal' },
  { key: 'fortnight', label: 'Fortnight', percent: 70, resetsAt: null, severity: 'normal' },
  { key: 'pictures', label: 'Pictures', percent: 5, resetsAt: null, severity: 'normal' },
];

let streams: FakeStream[] = [];

/** The browser's WebSocket, as much of it as the live store touches. */
class FakeStream {
  onmessage: ((event: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(readonly url: string) {
    streams.push(this);
  }
  close(): void {}
  usage(provider: string): void {
    const usage = { available: true, plan: null, windows: WINDOWS, credits: null, driving: [], resets: null, at: '2026-12-27T10:00:00Z' };
    this.onmessage?.(tagged('workbench', JSON.stringify({ kind: 'usage', provider, usage })));
  }
}

let asked: string[] = [];
let providersAnswer: () => Promise<unknown>;

const PAGES: Record<string, unknown> = {
  '/api/tags': [],
  '/api/settings/terminal': { shell: null, default: '/bin/sh', available: [] },
  '/api/settings/new-chat': { provider: null, profiles: {}, migrated: true, workers: null, autoApprove: false },
  '/api/settings/limits': { autoResume: false, stopAt: { 'made-up/system': 60 }, stopped: [] },
  '/api/settings/commit-message': { provider: null, profile: null, model: null, effort: null },
  '/api/settings/search': { provider: null, profile: null, model: null, effort: null, timeLimitSeconds: 60 },
};

async function command(body: { type: string; provider?: string }): Promise<unknown> {
  switch (body.type) {
    case 'providers.list':
      return providersAnswer();
    case 'profiles.list':
      return { profiles: [{ id: 'system', provider: body.provider, name: 'This computer', system: true }] };
    case 'profiles.standing':
      return { standing: { system: { signedIn: true } } };
    default:
      return {};
  }
}

beforeEach(() => {
  vi.resetModules();
  streams = [];
  asked = [];
  address = '';
  providersAnswer = async () => ({ providers: Object.values(described) });
  vi.stubGlobal('WebSocket', FakeStream);
  vi.stubGlobal('fetch', async (url: string, init?: { body?: string }) => {
    const path = new URL(url, 'http://localhost');
    asked.push(path.pathname + path.search);
    const body =
      path.pathname === '/api/workbench/command' ? await command(JSON.parse(init?.body ?? '{}')) : (PAGES[path.pathname] ?? {});
    return new Response(JSON.stringify(body), { status: 200 });
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** What a picker offers, opened as a keyboard opens it. */
async function choices(testId: string): Promise<string[]> {
  const trigger = await screen.findByTestId(testId);
  await waitFor(() => expect(trigger).toBeEnabled());
  // The list of providers is a request of its own.
  await act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))));
  fireEvent.keyDown(trigger, { key: 'Enter' });
  return (await screen.findAllByRole('option')).map((option) => option.textContent ?? '');
}

/** The usage stream says what the account of "Made Up" has used. */
function usageArrives(provider = 'made-up'): void {
  act(() => streams.at(-1)?.usage(provider));
}

/** The windows drawn, by name. */
function drawn(testId: string): (string | null)[] {
  return screen.queryAllByTestId(testId).map((window) => WINDOWS.find((w) => window.textContent?.includes(w.label))?.label ?? window.textContent);
}

describe('a provider only the server knows', () => {
  it('has its own name, colour and icon', async () => {
    const { ProviderBadge } = await import('@/workbench/provider-icon');
    render(<ProviderBadge provider={'made-up' as never} />);
    const badge = await screen.findByTestId('session-provider');
    await waitFor(() => expect(badge).toHaveTextContent('Made Up'));
    expect(decodeURIComponent(badge.innerHTML)).toContain('M4 4h16v16H4z');
    expect(badge.outerHTML).toContain('300');
  });

  it('signs in on the accounts screen, and one without accounts is left out', async () => {
    const { AccountsSettings } = await import('@/workbench/accounts-settings');
    render(<AccountsSettings />);
    expect(await screen.findByTestId('accounts-made-up')).toHaveTextContent('Made Up');
    expect(screen.getByTestId('account-add-made-up')).toBeEnabled();
    expect(screen.queryByTestId('accounts-bare')).toBeNull();
    expect(document.body.textContent).not.toMatch(NAMES_OF_REAL_PROVIDERS);
  });

  it('has a stop level drawn against the usage windows it names itself', async () => {
    const { LimitSettings } = await import('@/workbench/limit-settings');
    render(<LimitSettings />);
    expect(await screen.findByTestId('limit-stop-made-up/system')).toHaveAttribute('aria-checked', 'true');
    expect(screen.queryByTestId('limit-stop-bare/system')).toBeNull();
    usageArrives();
    expect(drawn('limit-stop-window')).toEqual(['Today', 'Fortnight', 'Pictures']);
    expect(document.body.textContent).not.toMatch(NAMES_OF_REAL_PROVIDERS);
  });

  it('says why its usage has no breakdown, and is read again when its usage is opened', async () => {
    const { UsageView } = await import('@/workbench/usage-view');
    render(<UsageView provider={'made-up' as never} onClose={() => {}} />);
    usageArrives();
    expect(drawn('usage-window')).toEqual(['Today', 'Fortnight', 'Pictures']);
    expect(await screen.findByText(described['made-up'].can.usageBreakdown)).toBeVisible();
    expect(asked.filter((path) => path.startsWith('/api/workbench/usage?'))).toEqual(['/api/workbench/usage?provider=made-up&breakdown=true']);
  });

  it('says why it has no usage, when it has none', async () => {
    const { UsageView } = await import('@/workbench/usage-view');
    render(<UsageView provider={'bare' as never} onClose={() => {}} />);
    expect(await screen.findByText(described.bare.can.usage)).toBeVisible();
  });

  it('can be the agent of a new chat', async () => {
    const { NewChatSettings } = await import('@/workbench/new-chat-settings');
    render(<NewChatSettings />);
    expect(await choices('new-chat-provider')).toEqual(['Automatic (Made Up)', 'Made Up', 'Bare']);
  });

  it('can write commit messages, unless it cannot answer outside a chat', async () => {
    const { CommitMessageSettings } = await import('@/workbench/commit-message-settings');
    render(<CommitMessageSettings />);
    expect(await choices('commit-message-provider')).toEqual(['Automatic (Made Up)', 'Made Up']);
  });

  it('can answer AI searches, unless it cannot answer outside a chat', async () => {
    const { SearchSettings } = await import('@/workbench/search-settings');
    render(<SearchSettings />);
    expect(await choices('search-provider')).toEqual(['Automatic (Made Up)', 'Made Up']);
  });

  it('has a section in Settings, and one with nothing to set has none', async () => {
    const { default: SettingsPage } = await import('@/app/settings/page');
    render(<SettingsPage />);
    expect(await screen.findByTestId('settings-section-made-up')).toHaveTextContent('Made Up');
    expect(screen.queryByTestId('settings-section-bare')).toBeNull();
    expect(screen.getByTestId('settings-nav').textContent).not.toMatch(NAMES_OF_REAL_PROVIDERS);
  });

  it('has a section in the settings of a project, when it has settings for one', async () => {
    const madeUp = described['made-up'];
    const forProjects = { ...madeUp, provider: 'by-project', name: 'By Project', can: { ...madeUp.can, projectSettings: true } };
    providersAnswer = async () => ({ providers: [...Object.values(described), forProjects] });
    const { ProjectSettingsScreen } = await import('@/components/project-settings-screen');
    const none = () => {};
    render(
      <ProjectSettingsScreen projectId="p1" projectName="Coffee" projectPath="/coffee" section={null} tab={null} connector={null} onConnector={none} onOpen={none} onTab={none} onHit={none} backHref="/" onUpdated={none} onGone={none} />,
    );
    expect(await screen.findByTestId('settings-section-by-project')).toHaveTextContent('By Project');
    expect(screen.queryByTestId('settings-section-made-up')).toBeNull();
    expect(screen.queryByTestId('settings-section-bare')).toBeNull();
    expect(screen.getByTestId('settings-nav').textContent).not.toMatch(NAMES_OF_REAL_PROVIDERS);
  });

  it('has modes with names of their own, and one that never asks is drawn as a danger', async () => {
    const { ModelModeChips } = await import('@/workbench/model-mode-chips');
    const Chips = ModelModeChips as ComponentType<ComponentProps<typeof ModelModeChips> & { provider: string }>;
    const { container, rerender } = render(<Chips provider="made-up" model={null} models={[]} permissionMode="ask" />);
    const chip = () => container.querySelector('[data-tone]');
    await waitFor(() => expect(chip()).toHaveTextContent('Ask'));
    expect(chip()).toHaveAttribute('data-tone', 'secondary');
    rerender(<Chips provider="made-up" model={null} models={[]} permissionMode="reckless" />);
    expect(chip()).toHaveTextContent('Reckless');
    await waitFor(() => expect(chip()).toHaveAttribute('data-tone', 'destructive'));
  });
});

describe('before the server has said which providers there are', () => {
  it('no screen names one', async () => {
    providersAnswer = () => new Promise(() => {});
    const { NewChatSettings } = await import('@/workbench/new-chat-settings');
    render(<NewChatSettings />);
    expect(await choices('new-chat-provider')).toEqual(['Automatic']);
  });
});
