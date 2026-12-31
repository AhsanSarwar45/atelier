import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { mediaFrames } from '@/__tests__/media-frames';
import { PanelButtons, SidePanel, usePanel } from '@/sift/panel';
import { SiftWindow } from '@/sift/window';

vi.mock('next/navigation', () => ({
  usePathname: () => location.pathname,
  useSearchParams: () => new URLSearchParams(location.search),
  useRouter: () => ({ back: () => history.back() }),
}));

const library = '/sift?view=library';
const card = {
  id: 'yt:rainforest1', title: 'A walk in the forest', site: 'youtube', status: 'scored', score: 82,
  duration: 150, rating: 0, saved: true, watched: true, position: null, subtitleStatus: null,
};
const shelf = (name: string) => screen.getByRole('region', { name });
const pane = (name: string) => shelf(name).querySelector<HTMLElement>('.overflow-x-auto')!;

let frames: ReturnType<typeof mediaFrames>;

beforeEach(() => {
  history.replaceState(null, '', library);
  vi.stubGlobal('fetch', async (address: string) => {
    const url = new URL(address, location.href);
    if (url.pathname === '/api/settings/sift/enabled') return Response.json({ enabled: true, error: null });
    if (url.pathname === '/api/sift/videos') {
      const items = url.searchParams.get('filter') === 'continue' ? [] : [card];
      return Response.json({ items, total: items.length });
    }
    // The video metadata and poster have not arrived yet.
    return new Promise<Response>(() => {});
  });
});

afterEach(() => {
  cleanup();
  frames.restore();
  history.replaceState(null, '', '/');
});

async function openWatched(options = {}) {
  frames = mediaFrames(options);
  const view = render(<SiftWindow>{null}</SiftWindow>);
  await screen.findByRole('region', { name: 'Watched' }, { timeout: 4000 });
  const column = shelf('Watched').parentElement!;
  column.scrollTop = 211;
  pane('Saved').scrollLeft = 270;
  pane('Watched').scrollLeft = 540;
  const link = within(shelf('Watched')).getByRole('link', { name: card.title });
  link.focus();
  document.addEventListener('click', event => event.preventDefault(), { once: true });
  fireEvent.click(link, { detail: 1 });
  history.pushState(null, '', link.getAttribute('href'));
  view.rerender(<SiftWindow>{null}</SiftWindow>);
  await screen.findByRole('region', { name: 'Video player' }, { timeout: 4000 });
  return () => {
    history.replaceState(null, '', library);
    act(() => { window.dispatchEvent(new PopStateEvent('popstate')); });
    view.rerender(<SiftWindow>{null}</SiftWindow>);
  };
}

it('restores both shelf offsets and the library column on Back', async () => {
  const back = await openWatched();
  back();
  expect([pane('Saved').scrollLeft, pane('Watched').scrollLeft, shelf('Watched').parentElement!.scrollTop]).toEqual([270, 540, 211]);
});

it('returns focus to the exact copy of the video on Back', async () => {
  const back = await openWatched();
  back();
  expect(within(shelf('Watched')).getByRole('link', { name: card.title })).toHaveFocus();
});

it('keeps a noninteractive thumbnail visible while the player waits for metadata', async () => {
  await openWatched();
  expect(frames.effects(220), 'thumbnail opening transition').toHaveLength(1);
  frames.finish();
  const poster = screen.getByRole('region', { name: 'Video player' }).querySelector('canvas, img');
  expect(poster).toBeInTheDocument();
  expect(poster?.closest('[aria-hidden="true"]')).toBeInTheDocument();
});

it('reverses an unfinished opening on Back and drops the temporary frame on completion', async () => {
  const back = await openWatched();
  back();
  expect(frames.effects(220)).toHaveLength(0);
  expect(frames.effects(170), 'return to the watched thumbnail').toHaveLength(1);
  frames.finish();
  expect(document.querySelector('canvas')).toBeNull();
});

it.each([{ reduced: true }, { decoded: false }])('skips movement for %o', async options => {
  const back = await openWatched(options);
  expect(frames.effects(220)).toHaveLength(0);
  back();
  expect(frames.effects(170)).toHaveLength(0);
  expect(document.querySelector('canvas')).toBeNull();
});

const params = new URLSearchParams();
const change = (edit: (query: URLSearchParams) => void) => edit(params);

function Panels() {
  const panel = usePanel(params, change);
  return (
    <>
      <PanelButtons {...panel} />
      <SidePanel {...panel} hidden={false}>{{ chat: 'Messages', transcript: 'Words' }}</SidePanel>
    </>
  );
}

it('returns focus before the panel finishes closing and allows an immediate reopen', () => {
  frames = mediaFrames();
  render(<Panels />);
  const button = screen.getByRole('button', { name: 'Transcript' });
  fireEvent.click(button, { detail: 1 });
  expect(frames.effects(220), 'panel entrance').toHaveLength(1);
  fireEvent.click(screen.getByRole('button', { name: 'Close' }), { detail: 1 });
  expect(button).toHaveFocus();
  expect(screen.queryByRole('complementary')).toBeNull();
  expect(frames.effects(220), 'panel exit').toHaveLength(1);
  fireEvent.click(button, { detail: 1 });
  act(() => frames.finish());
  const panel = screen.getByRole('complementary');
  expect(panel).toHaveTextContent('Words');
  fireEvent.keyDown(panel, { key: 'Escape' });
  expect(frames.effects(220)).toHaveLength(0);
  expect(screen.queryByText('Words')).toBeNull();
});
