import { useState } from 'react';

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it } from 'vitest';

import { mediaFrames } from '@/__tests__/media-frames';
import { AttachmentGrid } from '@/workbench/attachment-grid';
import { AttachmentTile } from '@/workbench/attachment-tile';
import { AttachmentViewer } from '@/workbench/attachment-viewer';
import { ChatMotion, useChatMotion } from '@/workbench/chat-motion';
import type { ImagePayload, LookableImage } from '@/workbench/protocol';

const video = { mime: 'video/mp4', dataUrl: 'data:video/mp4;base64,AA==', alt: 'Forest.mp4' };
const files = [
  { mime: 'image/png', dataUrl: 'data:image/png;base64,AA==', alt: 'Trees.png' },
  { mime: 'image/png', dataUrl: 'data:image/png;base64,AQ==', alt: 'Trail.png' },
  video,
];

function Attachments() {
  const motion = useChatMotion('sample');
  const [looking, setLooking] = useState<{ image: LookableImage; set?: readonly ImagePayload[] }>();
  return (
    <ChatMotion.Provider value={motion}>
      <AttachmentGrid files={files} onLook={(image, set) => setLooking({ image, set })} />
      <AttachmentTile file={video} onOpen={() => setLooking({ image: video })} />
      {looking && <AttachmentViewer {...looking} onClose={() => setLooking(undefined)} />}
    </ChatMotion.Provider>
  );
}

let frames: ReturnType<typeof mediaFrames>;
beforeEach(() => { frames = mediaFrames(); });
afterEach(() => {
  cleanup();
  frames.restore();
});

it.each(['attachment-thumb', 'message-attachment'])('expands a video from %s without delaying playback', id => {
  render(<Attachments />);
  fireEvent.click(screen.getByTestId(id), { detail: 1 });
  const player = screen.getByTestId('file-preview-video');
  expect(player).toHaveAttribute('autoplay');
  expect(player).toHaveAttribute('controls');
  expect(frames.effects(220), 'video opening transition').toHaveLength(1);
  frames.finish();
  fireEvent.click(screen.getByTestId('attachment-viewer-close'));
  expect(player).not.toBeInTheDocument();
  expect(frames.effects(220), 'video return transition').toHaveLength(1);
  frames.finish();
  expect(document.querySelector('canvas')).toBeNull();
});

it('crossfades adjacent images and leaves the controls in place', () => {
  render(<Attachments />);
  fireEvent.click(screen.getAllByTestId('message-image-open')[0]!, { detail: 1 });
  frames.finish();
  const next = screen.getByRole('button', { name: 'Next' });
  fireEvent.click(next, { detail: 1 });
  expect(screen.getByTestId('image-viewer-image')).toHaveAttribute('alt', 'Trail.png');
  expect(screen.getByRole('button', { name: 'Next' })).toBe(next);
  expect(frames.effects(120), 'attachment crossfade').toHaveLength(1);
  fireEvent.click(screen.getByRole('button', { name: 'Previous' }), { detail: 1 });
  expect(screen.getByTestId('image-viewer-image')).toHaveAttribute('alt', 'Trees.png');
  frames.finish();
  expect(document.querySelector('canvas')).toBeNull();
});

it('keeps keyboard stepping immediate and leaves video arrow keys to the player', () => {
  render(<Attachments />);
  fireEvent.click(screen.getAllByTestId('message-image-open')[0]!);
  frames.finish();
  fireEvent.keyDown(window, { key: 'ArrowRight' });
  expect(screen.getByTestId('image-viewer-image')).toHaveAttribute('alt', 'Trail.png');
  expect(frames.effects(120)).toHaveLength(0);
  fireEvent.keyDown(window, { key: 'ArrowRight' });
  const player = screen.getByTestId('file-preview-video');
  fireEvent.keyDown(player, { key: 'ArrowLeft' });
  expect(player).toBeInTheDocument();
});

it('returns to the selected video after stepping from a different file', () => {
  render(<Attachments />);
  fireEvent.click(screen.getAllByTestId('message-image-open')[1]!, { detail: 1 });
  frames.finish();
  fireEvent.click(screen.getByRole('button', { name: 'Next' }), { detail: 1 });
  expect(frames.effects(120)).toHaveLength(1);
  fireEvent.click(screen.getByTestId('attachment-viewer-close'), { detail: 1 });
  expect(frames.effects(120)).toHaveLength(0);
  expect(frames.effects(220)).toHaveLength(1);
  frames.finish();
  expect(document.querySelector('canvas')).toBeNull();
});

it('opens a video immediately with reduced motion', () => {
  frames.restore();
  frames = mediaFrames({ reduced: true });
  render(<Attachments />);
  fireEvent.click(screen.getByTestId('message-attachment'), { detail: 1 });
  expect(screen.getByTestId('file-preview-video')).toHaveAttribute('controls');
  expect(frames.effects(220)).toHaveLength(0);
  fireEvent.click(screen.getByTestId('attachment-viewer-close'));
  expect(document.querySelector('canvas')).toBeNull();
});

it.each([
  ['message-image-open', 'image-viewer-image', 'Next'],
  ['message-attachment', 'file-preview-video', 'Previous'],
])('steps from the displayed size and opacity of an opening %s', (tile, id, direction) => {
  render(<Attachments />);
  fireEvent.click(screen.getAllByTestId(tile)[0]!, { detail: 1 });
  const media = screen.getByTestId(id);
  const opening = frames.effects(220)[0]!;
  media.style.opacity = '0.72';
  media.getBoundingClientRect = () => new DOMRect(100, 110, 400, 225);
  opening.addEventListener('cancel', () => {
    media.style.opacity = '1';
    media.getBoundingClientRect = () => new DOMRect(20, 10, 800, 450);
  });
  fireEvent.click(screen.getByRole('button', { name: direction }), { detail: 1 });
  expect(document.querySelector('canvas')?.style.width).toBe('400px');
  const effect = frames.effects(120)[0]!.effect as KeyframeEffect;
  expect(Number(effect.getKeyframes()[0].opacity)).toBeCloseTo(.72);
});

it('keeps the outgoing zoomed image clipped to the viewport', () => {
  render(<Attachments />);
  fireEvent.click(screen.getAllByTestId('message-image-open')[0]!, { detail: 1 });
  frames.finish();
  fireEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
  frames.finish();
  const image = screen.getByTestId('image-viewer-image');
  image.getBoundingClientRect = () => new DOMRect(-180, -90, 1200, 675);
  fireEvent.click(screen.getByRole('button', { name: 'Next' }), { detail: 1 });
  expect(document.querySelector('canvas')?.style.clipPath).toBe('inset(100px 200px 125px 200px)');
});
