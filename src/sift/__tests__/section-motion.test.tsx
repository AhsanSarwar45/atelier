import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';

import { mediaFrames } from '@/__tests__/media-frames';
import type { View } from '@/sift/address';
import { useSectionMotion } from '@/sift/section-motion';

let frames: ReturnType<typeof mediaFrames>;
afterEach(() => {
  cleanup();
  frames.restore();
});

function Section({ view, count }: { view: View; count: number }) {
  const motion = useSectionMotion(view);
  return <main ref={motion.main}>
    <button onClick={() => motion.select('library')}>Library</button>
    {Array.from({ length: count }, (_, index) => <article key={view + index} data-sift-card="">{index}</article>)}
  </main>;
}

it('animates the first loaded cards after a tab change, skipping initial load and pagination', async () => {
  frames = mediaFrames();
  const view = render(<Section view="all" count={3} />);
  expect(frames.effects(240)).toHaveLength(0);
  fireEvent.click(screen.getByText('Library'));
  view.rerender(<Section view="library" count={0} />);
  view.rerender(<Section view="library" count={2} />);
  await waitFor(() => expect(frames.effects(240)).toHaveLength(2));
  fireEvent.wheel(screen.getByRole('main'));
  expect(frames.effects(240)).toHaveLength(2);
  frames.finish();
  expect(frames.effects(240)).toHaveLength(0);
  view.rerender(<Section view="library" count={4} />);
  expect(frames.effects(240)).toHaveLength(0);
});

it('stops waiting for late results when scrolling begins', async () => {
  frames = mediaFrames();
  const view = render(<Section view="all" count={3} />);
  fireEvent.click(screen.getByText('Library'));
  view.rerender(<Section view="library" count={0} />);
  fireEvent.wheel(screen.getByRole('main'));
  view.rerender(<Section view="library" count={2} />);
  await Promise.resolve();
  expect(frames.effects(240)).toHaveLength(0);
});

it('shows cards immediately when reduced motion is enabled', () => {
  frames = mediaFrames({ reduced: true });
  const view = render(<Section view="all" count={3} />);
  fireEvent.click(screen.getByText('Library'));
  view.rerender(<Section view="library" count={2} />);
  expect(screen.getAllByRole('article')).toHaveLength(2);
  expect(frames.effects(240)).toHaveLength(0);
});
