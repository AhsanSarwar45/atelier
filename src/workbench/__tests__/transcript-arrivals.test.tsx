import { createRef } from 'react';

import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { mediaFrames } from '@/__tests__/media-frames';
import { motionDuration } from '@/lib/interaction-motion';
import type { Video } from '@/sift/api';
import { Player } from '@/sift/player/player';
import { Transcript } from '@/sift/transcript';
import { ChatMotion, useChatMotion } from '@/workbench/chat-motion';
import { DrawnTranscript } from '@/workbench/drawn-transcript';
import type { DrawnRow } from '@/workbench/system-messages';

let frames: ReturnType<typeof mediaFrames>;
beforeEach(() => {
  frames = mediaFrames();
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    if (this.dataset.transcriptKey?.startsWith('message:')) return 112;
    return this.hasAttribute('data-index') || this.tagName === 'LI' ? 52 : 520;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(1000);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
});
afterEach(() => {
  cleanup();
  frames.restore();
});

function entrances(selector: string) {
  return frames.effects(motionDuration.feedback).flatMap(animation => {
    const effect = animation.effect as KeyframeEffect;
    const row = effect.target?.closest(selector);
    const keys = effect.getKeyframes();
    if (!row || !(Number(keys[0]?.opacity) < Number(keys.at(-1)?.opacity))) return [];
    return [row];
  });
}

const message = (id: string, text: string, role: 'user' | 'assistant' = 'assistant'): DrawnRow => ({
  row: 'other', item: { kind: 'message', id, role, text, images: [], done: false, parentId: null },
});
const notice: DrawnRow = {
  row: 'machine', id: 'retry', rank: 'note', family: 'waiting', kind: 'retry', audience: 'you',
  current: true, lines: [{ linkId: 'note:retry', text: 'Retrying', body: null }],
};
const tool: DrawnRow = {
  row: 'other', item: {
    kind: 'tool', id: 'read', name: 'Read', title: 'Read README.md', input: { path: 'README.md' },
    status: 'ok', seconds: 1, summary: null, parentId: null, diff: null, output: 'Notes',
  },
};

function chat(atBottom = false) {
  const pane = createRef<HTMLDivElement>();
  const used = new Set<string>();
  const first = message('first', 'Review the changes', 'user');
  function Conversation({ rows }: { rows: DrawnRow[] }) {
    const motion = useChatMotion('review');
    return <ChatMotion.Provider value={motion}>
      <DrawnTranscript rows={rows} loadedItems={rows.length} sessionId="review" pane={pane} atBottom={atBottom} used={used}
        mentions={{ split: text => [{ kind: 'text', text }] }} onLook={() => {}}
        toTheEnd={() => {}} stand={() => () => {}} />
    </ChatMotion.Provider>;
  }
  const view = render(<div ref={pane} data-transcript="" />);
  function show(rows: DrawnRow[]) {
    view.rerender(<div ref={pane} data-transcript=""><Conversation rows={rows} /></div>);
  }
  show([first]);
  frames.finish();
  return { first, show, pane };
}

const rows = '[data-transcript-key]';
it('fades in each arriving message, tool, thought and notice without moving the virtual rows', () => {
  const { first, show } = chat();
  show([first, message('request', 'Check the file', 'user'),
    { row: 'other', item: { kind: 'thinking', id: 'plan', text: 'Checking', done: true, parentId: null } },
    tool, notice, message('reply', 'Ready')]);
  const arriving = Array.from(document.querySelectorAll(rows)).slice(1);
  expect(arriving).toHaveLength(5);
  expect(entrances(rows).map(row => row.getAttribute('data-transcript-key')).sort(), 'missing transcript entrances')
    .toEqual(arriving.map(row => row.getAttribute('data-transcript-key')).sort());
  for (const row of arriving) expect(row.getAttribute('style')).toContain('translateY(');
});

it('does not replay a streaming message or animate a history prepend', () => {
  const { first, show } = chat();
  show([first, message('reply', 'Checking')]);
  frames.finish();
  show([message('older', 'Earlier'), first, message('reply', 'Checking the changes')]);
  expect(screen.getByText('Checking the changes')).toBeVisible();
  expect(entrances(rows)).toHaveLength(0);
});

it('renders incoming rows immediately with reduced motion', () => {
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: media.includes('prefers-reduced-motion'), addEventListener() {}, removeEventListener() {},
  }));
  const { first, show } = chat();
  show([first, tool, notice, message('reply', 'Ready')]);
  expect(screen.getByText('Ready')).toBeVisible();
  expect(entrances(rows)).toHaveLength(0);
});

it('fades in visible Sift transcript lines when captions arrive', () => {
  const player = new Player();
  const video = { id: 'demo' } as Video;
  const props = { player, video, refetch: () => {} };
  const loading = { lines: null, language: 'en', error: null, refetch: () => {} };
  const view = render(<Transcript {...props} spoken={loading} />);
  const lines = [{ start: 1, end: 2, text: 'Introduction' }, { start: 2, end: 4, text: 'The design' }];
  view.rerender(<Transcript {...props} spoken={{ ...loading, lines }} />);
  const items = screen.getAllByRole('listitem');
  expect(items).toHaveLength(2);
  expect(entrances('li').map(row => row.textContent), 'missing caption entrances')
    .toEqual(items.map(row => row.textContent));
});

it.each(['user', 'assistant'] as const)('moves the preceding row by its actual displacement on a %s message, leaving scrollTop alone', async role => {
  const { first, show, pane } = chat(true);
  const earlier = document.querySelector<HTMLElement>(rows)!;
  earlier.getBoundingClientRect = () => new DOMRect(80, 330, 180, 40);
  pane.current!.scrollTop = 150;
  show([first, message('next', 'Next', role)]);
  // The virtualizer corrects its estimate and the pane follows the end before paint.
  earlier.getBoundingClientRect = () => new DOMRect(80, 286, 180, 40);
  await Promise.resolve();
  const effects = frames.effects(motionDuration.move);
  expect(effects).toHaveLength(2);
  const effect = effects[0].effect as KeyframeEffect;
  expect(effect.target).toBe(earlier);
  expect(effect.getKeyframes().map(key => key.translate)).toEqual(['0px 44px', '0 0']);
  const arrival = effects[1].effect as KeyframeEffect;
  expect(arrival.target).toBe(document.querySelectorAll(rows)[1]);
  expect(arrival.getKeyframes().map(key => key.clipPath)).toEqual(['inset(44px -16px 0)', 'inset(0 -16px 0)']);
  expect(pane.current!.scrollTop).toBe(150);
});

it('leaves the earlier rows still while reading history', async () => {
  const { first, show } = chat(false);
  const earlier = document.querySelector<HTMLElement>(rows)!;
  show([first, message('next', 'Next')]);
  earlier.getBoundingClientRect = () => new DOMRect(80, 286, 180, 40);
  await Promise.resolve();
  expect(frames.effects(motionDuration.move)).toHaveLength(0);
});

it.each(['user', 'assistant'] as const)('keeps a %s message from flashing fully visible on an immediate second arrival', async role => {
  const { first, show } = chat(true);
  const earlier = document.querySelector<HTMLElement>(rows)!;
  earlier.getBoundingClientRect = () => new DOMRect(80, 330, 180, 40);
  const next = message('next', 'Check the file', role);
  show([first, next]);
  earlier.getBoundingClientRect = () => new DOMRect(80, 282, 180, 40);
  await Promise.resolve();
  const arriving = document.querySelectorAll<HTMLElement>(rows)[1]!;
  const startingFrame = () => frames.effects(motionDuration.move).flatMap(a => {
    const effect = a.effect as KeyframeEffect;
    if (effect.target?.closest(rows) !== arriving) return [];
    return [effect.getKeyframes()[0]!];
  });
  const opacity = () => startingFrame().reduce((value, key) => Math.min(value, Number(key.opacity ?? 1)), 1);
  const initialOpacity = opacity();
  expect(initialOpacity).toBeLessThan(1);

  // The next update lands before the first animation has advanced. The new
  // row must still be partly hidden behind the preceding message.
  arriving.getBoundingClientRect = () => new DOMRect(80, 322, 180, 48);
  show([first, next, notice]);
  arriving.getBoundingClientRect = () => new DOMRect(80, 286, 180, 48);
  await Promise.resolve();
  expect(opacity(), 'second arrival exposed the message in one frame').toBeCloseTo(initialOpacity);
});
