import { useState } from 'react';

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { Search } from '@/search/search';
import type { Card } from '@/sift/api';
import { markCard } from '@/sift/marks';
import { useFileSearch } from '@/workbench/file-search';
import { moveFile } from '@/workbench/open-files';
import { OpenFilesStrip } from '@/workbench/open-files-strip';

vi.mock('next/navigation', () => ({ useRouter: () => ({}), useSearchParams: () => new URLSearchParams() }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

// jsdom has no layout or Web Animations. Hold the first frame so the test
// can measure the visible position, including any movement of a parent.
function firstFrame(nodes: HTMLElement[], layout: (node: HTMLElement) => DOMRect) {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  for (const node of nodes) {
    node.animate = (frames) => {
      const first = (frames as Keyframe[])[0];
      node.style.translate = String(first.translate ?? '');
      node.style.transform = String(first.transform ?? '');
      return new EventTarget() as Animation;
    };
    node.getBoundingClientRect = () => {
      const rect = layout(node);
      for (let part: HTMLElement | null = node; part; part = part.parentElement) {
        const { transform, translate } = part.style;
        const xy = translate || transform.match(/translate(?:3d)?\(([^)]+)\)/)?.[1];
        if (!xy) continue;
        const [x, y = 0] = xy.split(/[, ]+/).map(parseFloat);
        rect.x += x;
        rect.y += y;
      }
      return rect;
    };
  }
}

it('keeps duplicate Sift cards in their own shelves when a video is liked', async () => {
  const video: Card = {
    id: 'video-1', site: 'rutube', title: 'Spring', titleEn: null, language: null, channel: null, creator: null,
    duration: 120, published: null, views: null, thumb: null, topic: null, subject: null, status: 'queued',
    error: null, score: null, scoring: false, rating: 0, saved: true, watched: true, position: null,
    subtitleStatus: null, claimsChecked: false, verdict: null, summary: null, aiUse: null, aiConfidence: null,
  };
  vi.stubGlobal('fetch', async () => Response.json({ ...video, rating: 1 }));
  render(<>{['Saved', 'Watched'].map(name => (
    <section key={name} aria-label={name}><article data-video-id={video.id}>{video.title}</article></section>
  ))}</>);
  const cards = screen.getAllByRole('article');
  firstFrame(cards, node => new DOMRect(24, 109 + 372 * cards.indexOf(node), 300, 304));
  await markCard(video, { rating: 1 });
  expect(cards.map(card => card.getBoundingClientRect().top), 'Sift card jumped between shelves').toEqual([109, 481]);
});

it('moves a file tab and its close button together during keyboard reordering', () => {
  function Files() {
    const [files, setFiles] = useState(['/a', '/b'].map(path => ({ path, preview: false })));
    return <OpenFilesStrip state={{ files, current: '/b' }}
      onMove={(from, to) => setFiles(moveFile(files, from, to))}
      onClose={() => {}} onCloseCurrent={() => {}} onPin={() => {}} onPreview={() => {}} />;
  }
  const { container } = render(<Files />);
  const tab = screen.getAllByTestId('open-file')[1];
  const close = screen.getAllByTestId('open-file-close')[1];
  firstFrame(Array.from(container.querySelectorAll<HTMLElement>('*')), node => {
    const wrapper = node.closest('[data-slot="tab"]');
    if (!wrapper) return new DOMRect(0, 0, 300, 44);
    const x = Array.from(container.querySelectorAll('[data-slot="tab"]')).indexOf(wrapper) * 120;
    if (node.matches('[data-testid="open-file-close"]')) return new DOMRect(x + 80, 0, 40, 44);
    return new DOMRect(x, 0, wrapper === node ? 120 : 80, 44);
  });
  fireEvent.keyDown(tab, { key: 'ArrowLeft', altKey: true, shiftKey: true });
  expect(screen.getAllByTestId('open-file')[0]).toBe(tab);
  expect(tab.getBoundingClientRect().left, 'file tab jumped to its destination').toBe(120);
  expect(close.getBoundingClientRect().left - tab.getBoundingClientRect().left, 'close button detached from the tab').toBe(80);
});

it('ignores stale file results during the next query debounce', async () => {
  function Files() {
    return <Search source={useFileSearch('/project')} onClose={() => {}} />;
  }
  vi.useFakeTimers();
  let release!: () => void;
  const pending = new Promise<void>(resolve => { release = resolve; });
  vi.stubGlobal('fetch', async (url: string) => {
    const q = new URL(url, location.href).searchParams.get('q');
    if (q === 'spring') await pending;
    return Response.json({ files: [{ path: q + '.md', abs: '/project/' + q + '.md', lines: [] }], next: null });
  });
  render(<Files />);
  const field = screen.getByTestId('search-input');
  fireEvent.change(field, { target: { value: 'spring' } });
  await act(async () => { await vi.advanceTimersByTimeAsync(210); });
  fireEvent.change(field, { target: { value: 'summer' } });
  await act(async () => {
    release();
    await vi.advanceTimersByTimeAsync(60);
  });
  const stale = screen.queryByTestId('search-file-path')?.textContent;
  await act(async () => { await vi.advanceTimersByTimeAsync(200); });
  expect(screen.getByTestId('search-file-path')).toHaveTextContent('summer.md');
  expect(stale, 'stale file results appeared under the new query').toBeUndefined();
});
