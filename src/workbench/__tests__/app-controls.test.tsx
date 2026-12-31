import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ChatWidgetView } from '@/workbench/chat-widget-view';
import type { ChatWidget } from '@/workbench/chat-widgets';
import { appControls } from '@/workbench/controls/app-controls';

/**
 * A control widget draws one of the app's own controls in the chat: the same
 * state and buttons its settings page has, and a link to that page. The app's
 * API is the only boundary stubbed; the server's answers are what is varied.
 */

type Answer = (body: Record<string, unknown>) => unknown;
let answer: Answer;
let sent: Record<string, unknown>[];

/** What the app answers about the connectors: none, and no server switched off. */
const NO_CONNECTORS: Record<string, unknown> = {
  'connectors.list': { connectors: [], services: [], accounts: [], projects: [], importable: 0 },
  'connectors.own': { servers: {} },
};

beforeEach(() => {
  sent = [];
  answer = () => ({});
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    const body = init?.body ? JSON.parse(String(init.body)) : {};
    sent.push(body);
    const value = NO_CONNECTORS[body.type] ?? answer(body);
    if (value instanceof Error) return new Response(JSON.stringify({ error: value.message }), { status: 500 });
    return new Response(JSON.stringify(value), { status: 200, headers: { 'content-type': 'application/json' } });
  }));
  vi.stubGlobal('open', vi.fn());
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const mcp: ChatWidget = { type: 'control', control: 'mcp.server', params: { provider: 'claude', id: 'linear' } };
const server = (auth: 'signedIn' | 'notSignedIn' | 'expired') =>
  ({
    servers: [{
      id: 'linear', name: 'linear', source: 'user', from: 'Account', transport: 'http', url: 'https://mcp.linear.app/mcp', auth,
      actions: [auth === 'signedIn' ? 'signOut' : 'signIn', 'remove'],
    }],
    places: [{ source: 'user', label: 'Account' }],
  });

describe('control widgets', () => {
  it.each(appControls().map((c) => [c.id, c] as const))('%s draws with an Open in settings link to its page', async (_id, control) => {
    answer = () => ({ servers: [], places: [], kinds: [], profiles: [] });
    const params = control.example as Record<string, string>;
    render(<ChatWidgetView widget={{ type: 'control', control: control.id, params }} />);
    const frame = screen.getByTestId('chat-widget');
    expect(frame).toHaveAttribute('data-widget', 'control');
    const href = control.link.replace(/\{(\w+)\}/g, (_, name: string) => encodeURIComponent(params[name] ?? ''));
    expect(await screen.findByRole('link', { name: 'Open in settings' })).toHaveAttribute('href', href);
  });

  it.each([[undefined, 'claude/linear'], ['work', 'claude/linear work']])('links a project\'s server to its page, for the account %s', async (account, item) => {
    render(<ChatWidgetView widget={{ type: 'control', control: 'mcp.project-server', params: { provider: 'claude', project: 'p1', id: 'linear', ...(account && { account }) } }} />);
    const link = await screen.findByRole('link', { name: 'Open in settings' });
    expect(new URL(link.getAttribute('href')!, 'http://x').searchParams.get('pitem')).toBe(item);
  });

  it('shows an MCP server that needs sign-in, and Sign in starts the app\'s sign-in', async () => {
    answer = (body) => body.type === 'mcp.list' ? server('notSignedIn') : { url: 'https://auth.example.test/authorize' };
    render(<ChatWidgetView widget={mcp} />);
    expect(await screen.findByText('Not signed in')).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Sign in to linear' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'mcp.login', provider: 'claude', id: 'linear' })));
    expect(window.open).toHaveBeenCalledWith('https://auth.example.test/authorize', '_blank', 'noopener');
  });

  it('offers the sign-in of a server whose sign-in state its provider does not know', async () => {
    answer = (body) => body.type === 'mcp.list' ? { ...server('notSignedIn'), servers: [{ ...server('notSignedIn').servers[0], auth: undefined }] } : {};
    render(<ChatWidgetView widget={mcp} />);
    expect(await screen.findByRole('button', { name: 'Sign in to linear' })).toBeVisible();
    expect(screen.queryByText('Not signed in')).toBeNull();
  });

  it('says Signed in once the server reports it, without being drawn again', async () => {
    let auth: 'signedIn' | 'notSignedIn' = 'notSignedIn';
    answer = (body) => body.type === 'mcp.list' ? server(auth) : {};
    render(<ChatWidgetView widget={mcp} />);
    expect(await screen.findByText('Not signed in')).toBeVisible();
    auth = 'signedIn';
    await act(async () => { window.dispatchEvent(new Event('focus')); });
    await waitFor(() => expect(screen.queryByText('Not signed in')).toBeNull());
    expect(screen.queryByRole('button', { name: 'Sign in to linear' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Open linear' }));
    expect(await screen.findByRole('button', { name: 'Sign out of linear' })).toBeVisible();
  });

  it('signs out from the server\'s own page', async () => {
    answer = (body) => body.type === 'mcp.list' ? server('signedIn') : {};
    render(<ChatWidgetView widget={mcp} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Open linear' }));
    expect(sent.some((b) => b.type === 'mcp.logout')).toBe(false);
    fireEvent.click(await screen.findByRole('button', { name: 'Sign out of linear' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'mcp.logout', id: 'linear' })));
  });

  it('turns a plugin on from the chat', async () => {
    answer = (body) => ({
      ok: true,
      kinds: [{ kind: 'plugins', label: 'Plugins', items: [{ id: 'skilltap@market', name: 'skilltap', path: '/p', enabled: body.enabled === true }] }],
    });
    render(<ChatWidgetView widget={{ type: 'control', control: 'plugin', params: { provider: 'claude', id: 'skilltap@market' } }} />);
    fireEvent.click(await screen.findByRole('switch', { name: 'skilltap on' }));
    await waitFor(() => expect(sent).toContainEqual(expect.objectContaining({ type: 'plugin.set-enabled', id: 'skilltap@market', enabled: true })));
    await waitFor(() => expect(screen.getByRole('switch', { name: 'skilltap on' })).toBeChecked());
  });

  it('draws only the settings group that was asked for, as its settings page has it', async () => {
    // jsdom lays nothing out, and a setting is looked for among what is drawn.
    vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([{}] as unknown as DOMRectList);
    answer = (body) => body.type ? { profiles: [], models: [], efforts: [], providers: [], permissionMode: 'default' } : { provider: 'claude', profiles: {}, migrated: true, workers: null, autoApprove: false };
    render(<ChatWidgetView widget={{ type: 'control', control: 'setting', params: { group: 'new-chat' } }} />);
    expect(await screen.findByTestId('new-chat-settings', undefined, { timeout: 10_000 })).toBeVisible();
    expect(screen.getByText('Commit messages')).not.toBeVisible();
  });

  it('says Loading until the server answers, then the state', async () => {
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    const answers = fetch;
    answer = () => server('notSignedIn');
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => { await held; return answers(url, init); }));
    render(<ChatWidgetView widget={mcp} />);
    expect(screen.getByRole('status', { name: 'Loading…' })).toBeVisible();
    await act(async () => { release(); });
    expect(await screen.findByText('Not signed in')).toBeVisible();
  });

  it('says what went wrong when the server refuses, and keeps the link', async () => {
    answer = () => new Error('The server is not responding.');
    render(<ChatWidgetView widget={mcp} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('The server is not responding.');
    expect(screen.getByRole('link', { name: 'Open in settings' })).toBeVisible();
  });

  it('says when the item has been removed, and keeps the link', async () => {
    answer = () => ({ servers: [], places: [] });
    render(<ChatWidgetView widget={mcp} />);
    expect(await screen.findByText('Not found')).toBeVisible();
    expect(screen.getByRole('link', { name: 'Open in settings' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Sign in' })).toBeNull();
  });

  it('keeps a long server name inside the widget', async () => {
    const id = 'a-very-long-mcp-server-name-that-goes-on-and-on-and-on-without-a-break';
    answer = () => ({ servers: [{ ...server('notSignedIn').servers[0], id, name: id }], places: [] });
    render(<ChatWidgetView widget={{ type: 'control', control: 'mcp.server', params: { provider: 'claude', id } }} />);
    const name = await screen.findByText(id);
    expect(name.className).toMatch(/\b(truncate|break-all|break-words)\b/);
  });

  it('is worked from the keyboard: Sign in is a button, then Open in settings is a link, in that order', async () => {
    answer = (body) => body.type === 'mcp.list' ? server('notSignedIn') : {};
    render(<ChatWidgetView widget={mcp} />);
    await screen.findByText('Not signed in');
    const button = screen.getByRole('button', { name: 'Sign in to linear' });
    const link = screen.getByRole('link', { name: 'Open in settings' });
    expect(button.tagName).toBe('BUTTON');
    expect(button).not.toHaveAttribute('tabindex', '-1');
    expect(link).not.toHaveAttribute('tabindex', '-1');
    expect(button.compareDocumentPosition(link) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('uses the words the settings page uses', async () => {
    answer = (body) => body.type === 'mcp.list' ? server('expired') : {};
    render(<ChatWidgetView widget={mcp} />);
    expect(await screen.findByText('Sign-in expired')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Sign in to linear' })).toHaveTextContent(/^Sign in$/);
    for (const control of appControls()) {
      expect(control.summary, control.id).toMatch(/^[A-Z][^.]*$/);
      for (const action of control.actions) expect(action.label, `${control.id}.${action.id}`).toMatch(/^[A-Z][a-z]+( [a-z]+)*$/);
    }
  });
});
