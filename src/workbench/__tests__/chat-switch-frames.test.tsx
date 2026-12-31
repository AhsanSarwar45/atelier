import { Profiler } from 'react';

import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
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

// Opening an older conversation can produce two snapshots. The first reports
// a dormant session before the provider returns its history.
const restoring = JSON.stringify({ ...EMPTY, state: 'dormant', stateLabel: 'Closed' });

it('keeps the loading status while a past chat is waiting for its first history page', async () => {
  const { rerender } = render(conversation('first-chat', () => {}));
  await screen.findByText('Report for first-chat');
  pending.add('past-chat');
  rerender(conversation('past-chat', () => {}));
  const pane = within(screen.getByTestId('transcript'));
  expect(pane.queryByText('Report for first-chat')).toBeNull();
  await act(async () => streams.get('past-chat')!(restoring));
  expect.soft(pane.queryByRole('status'), 'empty transcript during history restoration').not.toBeNull();
  await act(async () => streams.get('past-chat')!(snapshot('past-chat')));
  expect(pane.getByText('Report for past-chat')).toBeVisible();
  expect(pane.queryByTestId('chat-loading')).toBeNull();
});

it('keeps the selected preview visible until its history arrives', async () => {
  const id = 'preview-chat';
  await preloadChat(id);
  pending.add(id);
  render(conversation(id, () => {}));
  await screen.findByText('Report for preview-chat');
  await act(async () => streams.get(id)!(restoring));
  expect.soft(screen.getByTestId('transcript'), 'empty snapshot cleared the preview')
    .toHaveTextContent('Report for preview-chat');
  await act(async () => streams.get(id)!(snapshot(id)));
  expect(screen.getAllByText('Report for preview-chat')).toHaveLength(1);
});

it('preserves the reading position inside unchanged code when a newer snapshot arrives', async () => {
  const id = 'updated-chat';
  const report = JSON.parse(snapshot(id));
  report.items[0].text = 'Review\n\n```ts\nconst count = 42;\n```';
  pending.add(id);
  render(conversation(id, () => {}));
  const deliver = () => act(async () => streams.get(id)!(JSON.stringify(report)));
  await deliver();
  const pane = screen.getByTestId('transcript');
  const code = pane.querySelector('pre')!;
  expect(code).toHaveTextContent('const count');
  code.scrollLeft = 72;
  report.lastSeq++;
  report.items.push({ ...report.items[0], id: 'next-message', text: 'Reviewed' });
  await deliver();
  expect(pane).toHaveTextContent('Reviewed');
  expect(pane.querySelector('pre')?.scrollLeft, 'snapshot reset the code scroll position').toBe(72);
});

it('keeps unrelated code in place when a file path becomes a link after the first paint', async () => {
  const id = 'files-chat';
  const file = '/project/files-chat/src/history.ts';
  let release!: (reply: Response) => void;
  const disk = new Promise<Response>(resolve => { release = resolve; });
  const request = globalThis.fetch;
  vi.stubGlobal('fetch', (url: string, options?: RequestInit) =>
    new URL(url, location.origin).pathname === '/api/fs/exists' ? disk : request(url, options));
  const report = JSON.parse(snapshot(id));
  report.items[0].text = 'Review ' + file;
  report.items.push({ ...report.items[0], id: 'example', text: '```ts\nconst answer = 42;\n```' });
  pending.add(id);
  render(conversation(id, () => {}));
  await act(async () => streams.get(id)!(JSON.stringify(report)));
  const pane = screen.getByTestId('transcript');
  const code = pane.querySelector('pre')!;
  expect(code).toHaveTextContent('const answer');
  expect(within(pane).queryByTestId('path-chip')).toBeNull();
  code.scrollLeft = 68;
  release(Response.json({ exists: { [file]: true } }));
  await within(pane).findByTestId('path-chip');
  expect(pane.querySelector('pre')?.scrollLeft, 'file lookup reset the code scroll position').toBe(68);
});

it('never renders an unacknowledged send in the next conversation', async () => {
  const request = globalThis.fetch;
  let complete!: (reply: Response) => void;
  const pendingSend = new Promise<Response>(resolve => { complete = resolve; });
  vi.stubGlobal('fetch', (url: string, options?: RequestInit) =>
    new URL(url, location.origin).pathname === '/api/workbench/command' &&
    JSON.parse(String(options?.body ?? '{}')).type === 'prompt.send'
      ? pendingSend : request(url, options));
  const next = 'another-chat';
  await preloadChat(next);
  const seen: string[] = [];
  const record = () => {
    if (screen.queryByTestId('chat-tab')?.dataset.sessionId === next) {
      seen.push(screen.getByTestId('transcript').textContent ?? '');
    }
  };
  const { rerender } = render(conversation('sending-chat', record));
  await screen.findByText('Report for sending-chat');
  const editor = screen.getByTestId('composer');
  const text = 'This belongs in the first conversation';
  fireEvent.change(editor, { target: { value: text } });
  fireEvent.keyDown(editor, { key: 'Enter' });
  await within(screen.getByTestId('transcript')).findByText(text);
  rerender(conversation(next, record));
  await screen.findByText('Report for another-chat');
  await act(async () => complete(Response.json({})));
  expect(seen.length).toBeGreaterThan(0);
  expect(seen.filter(content => content.includes(text)), 'pending message flashed in another chat').toEqual([]);
});
