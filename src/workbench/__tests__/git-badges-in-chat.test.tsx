import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import ChatTab from '@/workbench/chat-tab';
import { EMPTY, type TranscriptMessage } from '@/workbench/fold';

const project = '/home/me/project';
const cwd = project + '/worktrees/review';
const sha = 'abaae9ff15124120357aae833cb5623f113aa146';
const tip = '6f15cb404e312388af8455a2e9d35b7f5b407389';
const branch = 'fix/chat-badges';
const longBranch = 'feature/' + 'chat-message-rendering-'.repeat(5) + 'review';
let messages: TranscriptMessage[];
let session = 0;

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push() {}, replace() {}, refresh() {} }),
  useSearchParams: () => new URLSearchParams(location.search),
}));

vi.mock('@/workbench/live-wire', async (load) => ({
  ...await load<typeof import('@/workbench/live-wire')>(),
  onChat: (_id: string, listener: { snapshot(data: string): void }) => {
    listener.snapshot(JSON.stringify({ ...EMPTY, state: 'idle', items: messages }));
    return () => {};
  },
}));

function commit(id: string) {
  return {
    sha: id, shortSha: id.slice(0, 7), subject: id === tip ? 'Branch tip' : 'Fix chat links',
    author: 'Alex', email: 'alex@example.test', date: '2026-12-30T12:00:00Z',
    parents: [], refs: id === tip ? [branch, longBranch] : ['HEAD -> main'],
  };
}

beforeEach(() => {
  // jsdom has no layout. The transcript mounts rows only inside a visible viewport.
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute('data-index') ? 112 : 640;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(390);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(640);
  localStorage.clear();
  localStorage.setItem('workbench.right-rail', '0');
  localStorage.setItem('workbench.left-rail', '0');
  vi.stubGlobal('WebSocket', class { close() {} });
  vi.stubGlobal('fetch', async (input: string) => {
    const { pathname, searchParams } = new URL(input, location.origin);
    if (pathname.startsWith('/api/workbench/session/')) return Response.json({ cwd, branch: 'main' });
    if (pathname.startsWith('/api/git/') && searchParams.get('path') === cwd) {
      if (pathname === '/api/git/branches') return Response.json({
        current: 'main', branches: ['main', branch, longBranch].map(name => ({
          name, upstream: null, isRemote: false, ahead: 0, behind: 0,
        })),
      });
      const ref = searchParams.get('ref') ?? searchParams.get('sha');
      const matches = ref && [branch, longBranch].some(name => ref === name || ref === 'refs/heads/' + name)
        ? [tip] : [sha, tip].filter(id => !ref || id.startsWith(ref) || (ref === 'main' && id === sha));
      if (pathname === '/api/git/log') return Response.json({ commits: matches.map(commit) });
      if (pathname === '/api/git/show' && matches.length === 1) {
        const detail = commit(matches[0]!);
        return Response.json({ commit: { ...detail, body: detail.subject, merge: false, comparedWith: null,
          committer: detail.author, committerEmail: detail.email, committerDate: detail.date }, files: [] });
      }
    }
    if (pathname === '/api/fs/exists') return Response.json({ exists: {} });
    return Response.json([]);
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function chat(...lines: string[]) {
  const id = 'git-badges-' + ++session;
  messages = lines.map((text, index) => ({
    kind: 'message', id: 'message-' + index, role: index ? 'user' : 'assistant',
    text, images: [], done: true, parentId: null,
  }));
  history.replaceState(null, '', '/project?id=project&tab=chat&chat=' + id);
  render(<ChatTab projectId="project" projectPath={project} openSessionId={id} />);
  const transcript = await screen.findByTestId('transcript');
  const body = within(transcript);
  await body.findByText(/Review/);
  return body;
}

it('opens a short commit ID in the chat diff viewer', async () => {
  const body = await chat('Review commit abaae9ff.');
  const button = await body.findByRole('button', { name: /abaae9ff/i });
  fireEvent.click(button);
  expect(await screen.findByTestId('commit-details')).toHaveAttribute('data-sha', sha);
});

it('opens the latest commit of the named branch', async () => {
  const body = await chat('Review the patch.', 'On `fix/chat-badges` please.');
  fireEvent.click(await body.findByRole('button', { name: /fix\/chat-badges/ }));
  expect(await screen.findByTestId('commit-details')).toHaveAttribute('data-sha', tip);
  expect(screen.getByTestId('chat-branch-chip')).toHaveAttribute('data-branch', 'main');
});

it('uses the commit and branch icons on standard badges', async () => {
  const body = await chat('Review `abaae9ff` on `main`.');
  const change = await body.findByRole('button', { name: /abaae9ff/i });
  const base = await body.findByRole('button', { name: /main/i });
  for (const badge of [change, base]) expect(badge).toHaveAttribute('data-slot', 'badge');
  expect(change.querySelector('svg.lucide-git-commit-horizontal')).toBeInTheDocument();
  expect(base.querySelector('svg.lucide-git-branch')).toBeInTheDocument();
});

it('keeps long branch names in a wrapping badge', async () => {
  const body = await chat('Review branch `' + longBranch + '`.');
  const button = await body.findByRole('button', { name: new RegExp(longBranch) });
  expect(button).toHaveClass('max-w-full', 'whitespace-normal');
  expect(button).toHaveTextContent(longBranch);
});

it('uses Git terminology in accessible names', async () => {
  const body = await chat('Review commit `abaae9ff` on branch fix/chat-badges.');
  expect(await body.findByRole('button', { name: /commit.*abaae9ff/i })).toBeVisible();
  expect(await body.findByRole('button', { name: /branch.*fix\/chat-badges/i })).toBeVisible();
});

it('keeps both badges keyboard accessible', async () => {
  const body = await chat('Review `abaae9ff` on `main`.');
  const change = await body.findByRole('button', { name: /abaae9ff/i });
  const ref = await body.findByRole('button', { name: /main/i });
  for (const button of [change, ref]) {
    expect(button.tagName).toBe('BUTTON');
    expect(button).toBeEnabled();
    expect(button.tabIndex).toBe(0);
    button.focus();
    expect(button).toHaveFocus();
  }
});

it('keeps the full commit ID when copied', async () => {
  const body = await chat('Review `' + sha + '`.');
  const button = await body.findByRole('button', { name: /abaae9f/i });
  expect(button.closest('[data-copy]')).toHaveAttribute('data-copy', sha);
});

it('leaves unrelated words, unknown revisions, commands and links intact', async () => {
  const body = await chat([
    'Review the main idea and the unknown revision `fff0000` on `fix/unknown`.',
    'Try `git show abaae9ff` or [abaae9ff](https://example.org/notes).',
    '```sh\ngit switch fix/chat-badges\n```',
  ].join('\n\n'));
  expect(body.getByText('fff0000').tagName).toBe('CODE');
  expect(body.getByText('fix/unknown').tagName).toBe('CODE');
  expect(body.getByText('git show abaae9ff').tagName).toBe('CODE');
  expect(body.getByRole('link', { name: 'abaae9ff' })).toHaveAttribute('href', 'https://example.org/notes');
  expect(body.queryByRole('button', { name: /main|fix\/|fff0000|abaae9ff/i })).toBeNull();
});
