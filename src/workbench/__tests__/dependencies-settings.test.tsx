import { render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { DependenciesSettings } from '../dependencies-settings';

const requestMock = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ request: requestMock }));

const tools = [
  ['git', 'Git', true], ['claude', 'Claude Code', true], ['codex', 'Codex CLI', false], ['browser', 'Browser', true],
].map(([tool, name, found]) => ({
  tool, name, installUrl: `https://example.test/${tool}`, requiredFor: `${tool} work`, found, ok: found,
  path: found ? `/tools/${tool}` : null, version: found ? `${tool} 1` : null,
  hint: `Install ${name}`,
}));

describe('Dependencies settings', () => {
  beforeEach(() => {
    requestMock.mockReset();
    requestMock.mockImplementation(async (url: string) => {
      if (url === '/api/environment') return new Response(JSON.stringify(tools), { status: 200 });
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    });
  });

  it('reports every dependency, and installs none itself', async () => {
    render(<DependenciesSettings />);

    expect(await screen.findByText('Browser')).toBeVisible();
    expect(screen.getByText('Claude Code')).toBeVisible();
    expect(screen.getByText('Codex CLI')).toBeVisible();
    expect(screen.getByText('Install Codex CLI')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Install' })).toBeNull();
  });
});
