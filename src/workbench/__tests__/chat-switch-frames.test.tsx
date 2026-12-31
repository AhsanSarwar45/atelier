import { Profiler } from 'react';

import { act, cleanup, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import ChatTab from '@/workbench/chat-tab';
import { EMPTY } from '@/workbench/fold';
import { preloadChat, useSessionFactsRead } from '@/workbench/use-session';

const streams = new Map<string, (data: string) => void>();
const pending = new Set<string>();

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push() {}, replace() {}, refresh() {} }),
  useSearchParams: () => new URLSearchParams(location.search),
}));

vi.mock('@/workbench/live-wire', async (load) => ({
  ...await load<typeof import('@/workbench/live-wire')>(),
  onChat: (id: string, listener: { snapshot(data: string): void }) => {
    streams.set(id, listener.snapshot);
    if (!pending.has(id)) listener.snapshot(snapshot(id));
    return () => streams.delete(id);
  },
}));

function snapshot(id: string) {
  return JSON.stringify({
    ...EMPTY, state: 'idle', lastSeq: 3,
    items: [{
      kind: 'message', id: id + '-message', role: 'assistant',
      text: 'Report for ' + id, images: [], done: true, parentId: null,
    }],
  });
}

beforeEach(() => {
  // Give the real virtualizer a visible viewport in jsdom.
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute('data-index') ? 112 : 640;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(640);
  localStorage.clear();
  localStorage.setItem('workbench.right-rail', '0');
  localStorage.setItem('workbench.left-rail', '0');
  vi.stubGlobal('WebSocket', class { close() {} });
  vi.stubGlobal('fetch', async (input: string) => {
    const { pathname, searchParams } = new URL(input, location.origin);
    if (pathname.startsWith('/api/workbench/session/')) {
      return Response.json({ cwd: '/project/' + pathname.split('/').pop(), branch: 'main' });
    }
    if (pathname === '/api/workbench/preview') return Response.json(JSON.parse(snapshot(searchParams.get('session')!)));
    if (pathname === '/api/fs/exists') return Response.json({ exists: {} });
    return Response.json([]);
  });
});

afterEach(() => {
  cleanup();
  pending.clear();
  streams.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function conversation(id: string, onRender: () => void) {
  history.replaceState(null, '', '/project?id=project&tab=chat&chat=' + id);
  return (
    <Profiler id="conversation" onRender={onRender}>
      <ChatTab projectId="project" projectPath="/project" openSessionId={id} />
    </Profiler>
  );
}

it.each(['revisited', 'preloaded'])('shows a %s chat without a loading commit while the stream is pending', async kind => {
  const selected = kind + '-spring';
  const other = kind + '-winter';
  const loading: boolean[] = [];
  const record = () => {
    if (screen.queryByTestId('chat-tab')?.dataset.sessionId === selected) {
      loading.push(!!screen.queryByTestId('chat-loading'));
    }
  };
  if (kind === 'preloaded') await preloadChat(selected);
  const { rerender } = render(conversation(kind === 'revisited' ? selected : other, record));
  if (kind === 'revisited') {
    await screen.findByText('Report for ' + selected);
    rerender(conversation(other, record));
  }
  await screen.findByText('Report for ' + other);
  pending.add(selected);
  loading.length = 0;
  rerender(conversation(selected, record));
  const pane = within(screen.getByTestId('transcript'));
  await pane.findByText('Report for ' + selected);
  expect(pane.queryByText('Report for ' + other)).toBeNull();
  expect(loading.length).toBeGreaterThan(0);
  expect(loading, 'cached conversation flashed a loading state').not.toContain(true);
});

it('never shows the previous folder or clears a cached folder during selection', async () => {
  const seen: string[] = [];
  function Header({ id }: { id: string }) {
    const facts = useSessionFactsRead(id);
    return <output>{facts?.facts.cwd}</output>;
  }
  const header = (id: string) => (
    <Profiler id="folder" onRender={() => seen.push(screen.getByRole('status').textContent ?? '')}>
      <Header id={id} />
    </Profiler>
  );
  const { rerender } = render(header('alpha'));
  await screen.findByText('/project/alpha');
  rerender(header('beta'));
  await screen.findByText('/project/beta');
  seen.length = 0;
  rerender(header('alpha'));
  await screen.findByText('/project/alpha');
  expect([...new Set(seen)], 'the folder changed after chat selection').toEqual(['/project/alpha']);
});

it('keeps a genuine cold load scoped to the latest chat on rapid reversal', async () => {
  const { rerender } = render(conversation('april', () => {}));
  await screen.findByText('Report for april');
  pending.add('may');
  rerender(conversation('may', () => {}));
  const pane = within(screen.getByTestId('transcript'));
  expect(pane.getByTestId('chat-loading')).toHaveAttribute('role', 'status');
  expect(pane.queryByText('Report for april')).toBeNull();
  const delayed = streams.get('may')!;
  rerender(conversation('april', () => {}));
  await screen.findByText('Report for april');
  await act(async () => delayed(snapshot('may')));
  expect(screen.getByTestId('transcript')).toHaveTextContent('Report for april');
  expect(screen.getByTestId('transcript')).not.toHaveTextContent('Report for may');
});
