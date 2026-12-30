/**
 * A provider has two names. The family of its models is what a person chats
 * with, picks and signs in to: Claude, ChatGPT, Gemini, DeepSeek. The app is
 * what is installed, started and updated: Claude Code, Codex CLI, Antigravity
 * CLI, DeepSeek Harness.
 */
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { providerSections } from '@/components/settings/provider-section';
import { providerInfo, providerList, whyUnavailable } from '@/workbench/provider-list';
import { SearchPanel } from '@/workbench/search-panel';
import { partLabel } from '@/workbench/storage-rules';
import { whatACommandDid } from '@/workbench/tool-call-summary';

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('@/lib/api', () => ({
  projects: { list: () => Promise.resolve([]) },
  request: () => Promise.resolve({ ok: false, status: 503 }),
}));

const FAMILIES = ['Claude', 'ChatGPT', 'Local models', 'Gemini', 'DeepSeek'];

afterEach(cleanup);

async function searchFor(text: string): Promise<HTMLInputElement> {
  await act(async () => void render(<SearchPanel projectId={null} projectPath={null} onClose={() => {}} />));
  const box = await waitFor(() => screen.getByTestId('search-input') as HTMLInputElement);
  await act(async () => void fireEvent.change(box, { target: { value: text } }));
  return box;
}

describe('the family of the models', () => {
  it('names each provider', () => {
    expect(providerList().providers.map((one) => one.name)).toEqual(FAMILIES);
  });

  it('names each provider in the settings menu', () => {
    const labels = providerSections(providerList().providers, new Map()).map((section) => section.label);
    expect(labels).toEqual(['Claude', 'ChatGPT', 'Gemini', 'DeepSeek']);
  });

  it('is what the search box suggests and writes', async () => {
    const box = await searchFor('provider:');
    const offered = screen.getAllByTestId('search-suggestion');
    // The first also shows the key that takes it.
    expect(offered.map((one) => one.textContent?.replace(/Tab$/, ''))).toEqual(FAMILIES);
    await act(async () => void fireEvent.click(offered[1]!));
    expect(box.value).toBe('provider:ChatGPT ');
  });

  it('is taken with Tab', async () => {
    const box = await searchFor('provider:chat');
    await act(async () => void fireEvent.keyDown(box, { key: 'Tab' }));
    expect(box.value).toBe('provider:ChatGPT ');
  });

  it('is what the Provider filter shows for a search written with an id or an app', async () => {
    await searchFor('provider:codex ');
    expect(screen.getByTestId('search-filter-provider')).toHaveTextContent('ChatGPT');
    cleanup();
    await searchFor('provider:"Antigravity CLI" ');
    expect(screen.getByTestId('search-filter-provider')).toHaveTextContent('Gemini');
  });
});

describe('the app', () => {
  it('is what is to be installed', () => {
    const codex = providerInfo(providerList().providers, 'codex')!;
    expect(whyUnavailable({ ...codex, availabilityReason: null })).toBe(`Install Codex CLI: ${codex.installUrl}`);
  });

  it('is what a command ran', () => {
    expect(whatACommandDid('codex exec')?.said).toBe('Ran Codex CLI exec');
    expect(whatACommandDid('agy models')?.said).toBe('Ran Antigravity CLI models');
    expect(whatACommandDid('claude mcp')?.said).toMatch(/^Ran Claude Code/);
  });

  it('is what takes up space in the storage settings', () => {
    const { providers } = providerList();
    expect(['claude', 'codex', 'antigravity', 'deepseek'].map((part) => partLabel(part, providers))).toEqual(['Claude Code', 'Codex CLI', 'Antigravity CLI', 'DeepSeek Harness']);
  });
});
