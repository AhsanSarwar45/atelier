/**
 * A screen that lacks a control says why, in the provider's own sentence. A
 * screen of a provider that can do it says nothing.
 */
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { AgentView } from '@/workbench/agent-view';
import type { SubagentRow } from '@/workbench/fold';
import { creditsRead, type PlanUsage } from '@/workbench/plan-usage';
import type { AgentControl, Provider } from '@/workbench/protocol';
import { providerList, setProviderList, type Ability } from '@/workbench/provider-list';
import { UsageView } from '@/workbench/usage-view';

const USAGE: PlanUsage = { available: true, plan: null, windows: [], credits: null, balances: [], driving: [], resets: null, at: '2026-12-27T10:00:00Z' };

const SERVER = {
  id: 'docs', name: 'docs', source: 'account', from: 'Account', transport: 'http', config: {}, enabled: true,
  actions: ['switch', 'remove'], subtitle: '', url: 'https://docs.example.com/mcp',
};

let servers: object[] = [];

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }), usePathname: () => '/', useSearchParams: () => new URLSearchParams() }));
vi.mock('@/workbench/live', async (real) => ({ ...(await real<object>()), usePlanUsage: () => USAGE }));
vi.mock('@/lib/api', () => ({
  request: async (_path: string, init?: { body?: string }) => {
    const ask = init?.body ? JSON.parse(init.body) : {};
    const answers: Record<string, unknown> = {
      'mcp.list': { servers, places: [], elsewhere: [] },
      'connectors.list': { connectors: [], services: [], accounts: [], projects: [], importable: 0 },
      'connectors.own': { servers: {} },
    };
    const answer = answers[ask.type] ?? { kinds: [{ kind: 'plugins', label: 'Plugins', items: [] }] };
    return new Response(JSON.stringify(answer), { status: 200 });
  },
}));

afterEach(cleanup);

// Every real provider may do all of it, so one that cannot is made up.
const { providers } = providerList();
const able = providers.find((one) => Object.values(one.can).every((can) => can === true))!;
const can = (ability: Ability) => providers.find((one) => one.can[ability] === true)!.provider;
const cannot = (ability: Ability) => {
  const provider = 'made-up' as Provider;
  const why = `Made Up has no ${ability}.`;
  setProviderList({ providers: [...providers, { ...able, provider, name: 'Made Up', can: { ...able.can, [ability]: why } }] });
  return { provider, why };
};
const said = (ability: Ability) => screen.queryByTestId(`provider-cannot-${ability}`)?.textContent;

describe('what a provider cannot do', () => {
  it('is said beside its usage', () => {
    for (const ability of ['usageReset', 'usageBreakdown'] as const) {
      const { provider, why } = cannot(ability);
      render(<UsageView provider={provider} onClose={() => {}} />);
      expect(said(ability)).toBe(why);
      cleanup();
      render(<UsageView provider={can(ability)} onClose={() => {}} />);
      expect(said(ability)).toBeUndefined();
      cleanup();
    }
  });

  it('is said on a subagent at work', () => {
    const row: SubagentRow = {
      id: 'one', toolCallId: 'call', kind: 'subagent', what: 'Look for a kiwi', agentType: null, model: null, effort: null, state: 'running',
      note: null, seconds: 1, tokens: 0, calls: 0, result: null, startedAt: '2026-12-27T10:00:00Z', heardAt: 0, relayed: [],
    } as unknown as SubagentRow;
    const open = (provider: Provider, state: SubagentRow['state'], controls: AgentControl[]) => {
      cleanup();
      render(<AgentView row={{ ...row, state }} items={[]} sessionId="chat" controls={controls} provider={provider} mentions={{ split: (text) => [{ kind: 'text', text }] }} onClose={() => {}} />);
      return said('stopSubagent');
    };
    const { provider, why } = cannot('stopSubagent');
    expect(open(provider, 'running', [])).toBe(why);
    expect(open(provider, 'done', [])).toBeUndefined();
    expect(open(can('stopSubagent'), 'running', ['stop'])).toBeUndefined();
  });

  it('is said under the MCP servers that may need a sign-in', async () => {
    const { provider, why } = cannot('mcpSignIn');
    const list = async (provider: Provider, transport: string) => {
      cleanup();
      servers = [{ ...SERVER, transport }];
      render(<McpServersPanel provider={provider} profileId="system" />);
      await screen.findByTestId('mcp-server-docs');
      return said('mcpSignIn');
    };
    expect(await list(provider, 'http')).toBe(why);
    expect(await list(provider, 'stdio')).toBeUndefined();
    expect(await list(can('mcpSignIn'), 'http')).toBeUndefined();
  });

  it('is said under the plugins', async () => {
    const { provider, why } = cannot('marketplaces');
    const list = async (provider: Provider) => {
      cleanup();
      render(<ExtensionsPanel provider={provider} scope={{ kind: 'account' }} />);
      await screen.findByTestId('extensions-plugins');
      return said('marketplaces');
    };
    expect(await list(provider)).toBe(why);
    expect(await list(can('marketplaces'))).toBeUndefined();
  });
});

it('credits are money that was used', () => {
  const none = { enabled: true, percent: null, used: null, limit: null, currency: null, remaining: null };
  expect(creditsRead(none)).toBe('Available');
  expect(creditsRead({ ...none, enabled: false })).toBe('Off');
  expect(creditsRead({ ...none, percent: 20, used: 4, limit: 20, currency: 'USD' })).toBe('20% used · $4.00 of $20.00');
});
