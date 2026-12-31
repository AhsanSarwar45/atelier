// @vitest-environment jsdom
// @vitest-environment-options { "url": "http://atelier.local:3008/project?id=p1&tab=files" }
/**
 * Files on a device other than the server's computer, such as a phone.
 *
 * "Open in editor" and "Reveal in file manager" start a program on the server's
 * computer, so another device must not offer them. It needs a visible Download
 * instead. The server says which device is asking (`GET /api/device`); only
 * `fetch` and the Android app's bridge are replaced here.
 */
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { AgentFilesBrowser } from '@/components/agent-files-browser';
import { ProjectCard } from '@/components/project-card';
import { Toaster } from '@/components/ui/toaster';
import { DiffTable } from '@/workbench/diff-table';
import { FileViewer } from '@/workbench/file-viewer';
import type { DiffRow } from '@/workbench/line-diff';
import { PathsOpenProvider } from '@/workbench/open-path';
import { PathChip } from '@/workbench/path-chip';
import { usePathActions } from '@/workbench/path-menu';
import { PathQuickView } from '@/workbench/path-quick-view';
import { forgetServerComputer } from '@/workbench/server-computer';

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), prefetch: vi.fn() }),
  usePathname: () => '/project',
  useSearchParams: () => new URLSearchParams('id=p1&tab=files'),
}));
const agentFile = { id: 'one', provider: 'claude', scope: 'personal', category: 'instructions', name: 'CLAUDE.md', path: '/home/me/.claude/CLAUDE.md', relativePath: 'CLAUDE.md', format: 'markdown', size: 12, modifiedAt: '2026-08-28T00:00:00.000Z' };
vi.mock('@/workbench/use-session', async (real) => ({
  ...(await real<typeof import('@/workbench/use-session')>()),
  sendCommand: async (command: { type: string }) =>
    command.type === 'agent-files.list' ? { files: [agentFile] } : { content: '# Hello', truncated: false },
}));

const ROOT = '/home/me/project';
const APK = `${ROOT}/Downloads/room-panel.apk`;
const EDITOR = /open in (external )?editor|open in external application/i;
const REVEAL = /reveal in file manager/i;

/** What the server answers about this device, or null for a failed request. */
let serverComputer: boolean | null;
let asked: string[];
let toApp: Array<Record<string, unknown>>;

beforeEach(() => {
  forgetServerComputer();
  serverComputer = false;
  asked = [];
  toApp = [];
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    asked.push(url);
    const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
    if (url.includes('/api/device')) return serverComputer === null ? json({ error: 'down' }, 500) : json({ serverComputer });
    if (url.includes('/api/git/trees')) return json({ trees: [{ path: ROOT }], place: ROOT });
    if (url.includes('/api/fs/read')) return json({ kind: 'binary', size: 852_992 });
    return json({}, 404);
  }));
  (window as { AtelierApp?: unknown }).AtelierApp = Object.assign(new EventTarget(), {
    postMessage: (text: string) => toApp.push(JSON.parse(text)),
  });
});
afterEach(() => {
  vi.unstubAllGlobals();
  delete (window as { AtelierApp?: unknown }).AtelierApp;
});

const settle = () => act(async () => { await new Promise((done) => setTimeout(done, 50)); });
const downloads = () => toApp.filter((message) => message.type === 'download');
const named = (name: RegExp) => [
  ...screen.queryAllByRole('button', { name }),
  ...screen.queryAllByRole('menuitem', { name }),
];

const viewer = () => render(<FileViewer root={ROOT} path={APK} file={{ kind: 'binary', size: 852_992 }} />);

function Conversation({ path = `${ROOT}/x.ts` }: { path?: string }) {
  const paths = usePathActions();
  return <div {...paths.chips}><PathChip absolute={path} raw={path} line={null} />{paths.menu}</div>;
}

/** Every place that offers to open a file in a program on the server's computer. */
const SURFACES: Record<string, () => Promise<void>> = {
  'the file viewer': async () => { viewer(); },
  'the menu of a path': async () => {
    render(<PathsOpenProvider projectPath={ROOT}><Conversation /></PathsOpenProvider>);
    await settle();
    fireEvent.contextMenu(screen.getByTestId('path-chip'), { clientX: 40, clientY: 60 });
    await screen.findByTestId('path-menu');
  },
  'the quick view': async () => {
    render(<PathQuickView target={{ absolute: '/home/me/other.apk', line: null, endLine: null }} onGo={vi.fn()} onClose={vi.fn()} />);
  },
  'the menu of a diff': async () => {
    const rows = [{ kind: 'same', left: 'a', right: 'a', leftNo: 1, rightNo: 1 }] as unknown as DiffRow[];
    render(<DiffTable rows={rows} language="typescript" path="src/a.ts" root={ROOT} />);
    fireEvent.contextMenu(screen.getByTestId('diff-table'), { clientX: 10, clientY: 10 });
    await screen.findByTestId('diff-menu-download');
  },
  'agent files': async () => {
    render(<AgentFilesBrowser />);
    await screen.findByTestId('agent-file-name');
  },
  'a project card': async () => {
    render(<ProjectCard id="p1" name="Home" path={ROOT} tags={[]} />);
  },
};

describe('files on another device', () => {
  it.each(Object.keys(SURFACES))('%s hides the actions of the server computer', async (name) => {
    await SURFACES[name]();
    await settle();
    expect(named(EDITOR), 'offers an editor on another computer').toEqual([]);
    expect(named(REVEAL), 'offers a file manager on another computer').toEqual([]);
  });

  it.each(Object.keys(SURFACES))('%s keeps those actions on the server computer', async (name) => {
    serverComputer = true;
    await SURFACES[name]();
    await waitFor(() => expect(named(EDITOR).length).toBeGreaterThan(0));
  });

  it('a binary file downloads from a labelled button and from the header', async () => {
    viewer();
    const pane = screen.getByTestId('file-viewer-binary');
    const labelled = [...pane.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Download');
    expect(labelled, 'the binary pane has no Download button').toBeTruthy();
    fireEvent.click(labelled!);
    fireEvent.click(screen.getByTestId('file-viewer-download'));
    const one = { type: 'download', url: `/api/fs/media?path=${encodeURIComponent(APK)}`, name: 'room-panel.apk' };
    expect(downloads()).toEqual([one, one]);
  });

  it('the quick view downloads its file', async () => {
    await SURFACES['the quick view']();
    fireEvent.click(await screen.findByTestId('path-quick-view-download'));
    expect(downloads()).toMatchObject([{ name: 'other.apk' }]);
  });

  it('a download in the Android app is confirmed on the page', async () => {
    render(<Toaster />);
    viewer();
    fireEvent.click(screen.getByTestId('file-viewer-download'));
    expect(await screen.findByText('Downloading room-panel.apk'), 'nothing confirmed the download').toBeInTheDocument();
  });

  it('a path outside a project downloads instead of opening on the server computer', async () => {
    render(<Conversation path={APK} />);
    await settle();
    fireEvent.click(screen.getByTestId('path-chip'));
    await waitFor(() => expect(downloads()).toHaveLength(1));
    expect(asked.filter((url) => url.includes('open-external'))).toEqual([]);
  });

  it('a failed device request leaves Download and hides the rest', async () => {
    serverComputer = null;
    viewer();
    await settle();
    expect(screen.getByTestId('file-viewer-download')).toBeEnabled();
    expect(named(EDITOR)).toEqual([]);
    expect(named(REVEAL)).toEqual([]);
  });

  it('every Download button can be focused and has a name', async () => {
    viewer();
    const buttons = screen.getAllByRole('button', { name: 'Download' });
    expect(buttons).toHaveLength(2);
    for (const button of buttons) {
      button.focus();
      expect(button).toHaveFocus();
    }
  });
});
