import { act, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { ChatWidgetView } from '@/workbench/chat-widget-view';
import { widget as read } from '@/workbench/chat-widgets';
import { appControls } from '@/workbench/controls/app-controls';
import { emptyProviderList, providerList, setProviderList, type ProviderInfo } from '@/workbench/provider-list';

import madeUp from '../../../server/tests/fixtures/made-up/provider.json';

/**
 * The list of controls the screens are built with names no provider: which
 * provider has which control is what the server says of the ones it runs.
 */
const added = madeUp['made-up'] as unknown as ProviderInfo;
const id = 'skilltap';
const page = `section.${added.provider}`;
const widget = (control: string, params?: Record<string, string>) => read({ type: 'control', control, ...(params && { params }) });
const add = (can: Partial<ProviderInfo['can']>) =>
  setProviderList({ providers: [...providerList().providers, { ...added, can: { ...added.can, ...can } }] });

afterEach(() => vi.unstubAllGlobals());

describe('the controls of the providers that run', () => {
  it('has a settings page for each provider with settings, and says what is on it', () => {
    add({ settings: true, projectSettings: true, defaults: true, mcp: true, plugins: 'It has no plugins.' });
    const control = appControls().find((one) => one.id === page);
    expect(control).toMatchObject({
      title: added.name,
      summary: `Settings for ${added.name}'s defaults and connectors for each account`,
      link: `/settings?section=${added.provider}`,
      params: [],
    });
    expect(appControls().find((one) => one.id === `project-${page}`)?.link).toBe(`/project?id={project}&settings=${added.provider}`);
    for (const { id: one, title, summary } of appControls()) expect(one + title + summary).not.toContain('{');
  });

  it('has no settings page in a project for a provider whose settings are for an account only', () => {
    add({ settings: true, projectSettings: 'Its settings are for an account.' });
    const pages = appControls().map((one) => one.id);
    expect(pages).toContain(page);
    expect(pages).not.toContain(`project-${page}`);
  });

  it('refuses a control the provider does not have', () => {
    add({ settings: 'It has no settings.', mcp: true, plugins: 'It has no plugins.' });
    expect(widget(page)).toBeNull();
    expect(widget('plugin', { provider: added.provider, id })).toBeNull();
    expect(widget('mcp.server', { provider: added.provider, id })).not.toBeNull();
    expect(widget('mcp.server', { provider: 'nobody', id })).toBeNull();
  });

  it('keeps a control drawn before the server has said which providers run, and names it then', async () => {
    vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>(() => {})));
    const known = providerList();
    setProviderList(emptyProviderList());
    const early = widget(page);
    expect(widget('mcp.server', { provider: added.provider, id })).not.toBeNull();
    expect(widget('no.such.control')).toBeNull();
    render(<ChatWidgetView widget={early!} />);
    expect(screen.getByRole('link', { name: 'Open in settings' })).toHaveAttribute('href', `/settings?section=${added.provider}`);
    act(() => {
      setProviderList(known);
      add({ settings: true });
    });
    expect(await screen.findByRole('heading', { name: added.name })).toBeVisible();
  });
});
