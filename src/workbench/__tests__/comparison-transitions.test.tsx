import { useState } from 'react';

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { mediaFrames } from '@/__tests__/media-frames';
import { motionDuration } from '@/lib/interaction-motion';
import { AttachmentViewer } from '@/workbench/attachment-viewer';
import { ChatMotion, useChatMotion } from '@/workbench/chat-motion';
import { ImageComparisonView } from '@/workbench/image-comparison';
import type { ImageComparison } from '@/workbench/protocol';

function Comparison({ mode }: { mode: ImageComparison['mode'] }) {
  const motion = useChatMotion('preview');
  const [open, setOpen] = useState<ImageComparison>();
  return <ChatMotion.Provider value={motion}>
    <ImageComparisonView comparison={{
      mode,
      before: { alt: 'Original', mime: 'image/png', dataUrl: 'data:image/png;base64,AA==' },
      after: { alt: 'Updated', mime: 'image/png', dataUrl: 'data:image/png;base64,AQ==' },
    }} onLook={setOpen} />
    {open && <AttachmentViewer image={open} onClose={() => setOpen(undefined)} />}
  </ChatMotion.Provider>;
}

let frames: ReturnType<typeof mediaFrames>;
afterEach(() => {
  cleanup();
  frames.restore();
});

function open(mode: ImageComparison['mode'], reduced = false, loading = false) {
  frames = mediaFrames({ reduced });
  render(<Comparison mode={mode} />);
  const inline = screen.getByTestId('image-comparison');
  if (loading) {
    vi.spyOn(HTMLImageElement.prototype, 'naturalWidth', 'get').mockImplementation(function (this: HTMLImageElement) {
      return inline.contains(this) ? 640 : 0;
    });
  }
  // The generic media fixture gives a dialog one large image. In the
  // two-column layout each side occupies half the horizontal space.
  for (const [index, image] of Array.from(inline.querySelectorAll('img')).entries()) {
    if (mode === 'side_by_side') image.getBoundingClientRect = () => new DOMRect(80 + index * 250, 250, 240, 135);
  }
  if (mode === 'wipe') fireEvent.keyDown(inline, { key: 'ArrowRight' });
  const name = mode === 'wipe' ? 'Open comparison to zoom' : 'Open Updated comparison to zoom';
  fireEvent.click(screen.getByRole('button', { name }), { detail: 1 });
  expect(screen.getByTestId('image-viewer-comparison')).toHaveAttribute('data-mode', mode);
}

function transforms(duration: number = motionDuration.exit) {
  return frames.effects(duration).filter(animation => {
    const effect = animation.effect as KeyframeEffect;
    const keys = effect.getKeyframes();
    return keys[0]?.scale !== keys.at(-1)?.scale || keys[0]?.transform !== keys.at(-1)?.transform;
  });
}

it.each(['side_by_side', 'wipe'] as const)('expands the %s comparison from its thumbnail', mode => {
  open(mode);
  expect(transforms().length, 'missing comparison expansion').toBeGreaterThanOrEqual(mode === 'wipe' ? 1 : 2);
});

it('starts the expansion before the viewer images finish decoding', () => {
  open('side_by_side', false, true);
  expect(transforms()).toHaveLength(2);
  const viewer = screen.getByTestId('image-viewer-comparison');
  expect(viewer.querySelectorAll('canvas')).toHaveLength(2);
  const [first, second] = viewer.querySelectorAll('img');
  fireEvent.load(first);
  expect(viewer.querySelectorAll('canvas')).toHaveLength(1);
  fireEvent.error(second);
  expect(viewer.querySelectorAll('canvas')).toHaveLength(0);
});

it.each(['side_by_side', 'wipe'] as const)('returns the %s comparison to its thumbnail on close', mode => {
  open(mode);
  frames.finish();
  fireEvent.click(screen.getByRole('button', { name: 'Close the image' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(transforms(170).length, 'missing comparison return').toBeGreaterThanOrEqual(mode === 'wipe' ? 1 : 2);
  frames.finish();
  expect(document.querySelector('canvas')).toBeNull();
});

it('keeps the chosen divider position when opening a wipe', () => {
  open('wipe');
  expect(screen.getByRole('slider', { name: 'Before and after split' }), 'wipe position reset')
    .toHaveAttribute('aria-valuenow', '52');
});

it('reveals the right image from the divider as the two sides separate', () => {
  open('wipe');
  frames.finish();
  fireEvent.click(screen.getByRole('radio', { name: 'Side by side' }));
  const right = screen.getByTestId('comparison-zoom-viewport-1');
  const layer = frames.effects(motionDuration.exit).map(animation => animation.effect as KeyframeEffect)
    .find(effect => effect.target === right);
  expect(layer?.getKeyframes().map(key => key.clipPath)).toEqual(['inset(0 0 0 52%)', 'inset(0 0 0 0%)']);
});

it('lets a zoom start while the outer viewport continues expanding', () => {
  open('wipe');
  const expanding = transforms()[0];
  fireEvent.pointerDown(screen.getByTestId('comparison-zoom-viewport'), { button: 0 });
  fireEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
  expect(screen.getByTestId('image-zoom-level')).toHaveTextContent('150%');
  expect(transforms()).toContain(expanding);
});

it('keeps the pan, viewport and divider crop on the first frame of a zoomed return', () => {
  open('wipe');
  frames.finish();
  const pair = screen.getByTestId('image-viewer-comparison').querySelectorAll('img');
  // The viewport is 800 by 450 at (20, 10), with the split at x=436.
  pair.forEach(image => { image.getBoundingClientRect = () => new DOMRect(-364, -215, 1600, 900); });
  fireEvent.click(screen.getByRole('button', { name: 'Close the image' }));
  const crops = transforms(170).map(effect => (effect.effect as KeyframeEffect).getKeyframes()[0]?.clipPath);
  expect(crops).toEqual(['inset(25% 26% 25% 24%)', 'inset(25% 50% 25% 24%)']);
});

it('animates the change from side by side to wipe', () => {
  open('side_by_side');
  frames.finish();
  const pair = screen.getByTestId('image-viewer-comparison').querySelectorAll('img');
  pair.forEach((image, i) => { image.getBoundingClientRect = () => new DOMRect(20 + i * 410, 10, 390, 450); });
  fireEvent.click(screen.getByRole('radio', { name: 'Wipe' }), { detail: 1 });
  expect(screen.getByTestId('image-viewer-comparison')).toHaveAttribute('data-mode', 'wipe');
  expect(transforms().length, 'missing comparison layout transition').toBeGreaterThan(0);
});

it('keeps comparison controls usable without motion', () => {
  open('wipe', true);
  expect(transforms()).toHaveLength(0);
  fireEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
  expect(screen.getByTestId('image-zoom-level')).toHaveTextContent('150%');
  fireEvent.click(screen.getByRole('button', { name: 'Close the image' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(transforms(170)).toHaveLength(0);
});
