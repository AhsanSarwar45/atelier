import { render, within } from '@testing-library/react';
import { expect, it } from 'vitest';

import { EMPTY, foldAll, reduce } from '@/workbench/fold';
import type { WbpEvent } from '@/workbench/protocol';
import { ToolRow } from '@/workbench/transcript-rows';

function read(mime: string, embedded = false, ok = true) {
  const name = mime === 'image/png' ? 'small.png' : 'clip.mp4';
  const path = '/tmp/' + name;
  const file = { mime, alt: name, dataUrl: '/api/media/' + name };
  const events = [
    { type: 'tool.started', name: 'Read', title: 'Read ' + path, input: { file_path: path }, parentToolCallId: null },
    ...(embedded ? [{ type: 'image', messageId: null, image: file }] : []),
    { type: 'tool.completed', ok, output: '[' + path + '](' + path + ')', media: ok ? [file] : [] },
  ].map((event, seq) => ({ ...event, seq: seq + 1, sessionId: 'chat', toolCallId: 'read', at: '2026-08-20T00:00:00Z' })) as WbpEvent[];
  return [events.reduce(reduce, EMPTY), foldAll(events)].map(view => {
    const item = view.items.find(row => row.kind === 'tool')!;
    return render(<ToolRow item={item} nested={false} />).container;
  });
}

it('shows a captured image in the attachment grid live and on replay', () => {
  for (const row of read('image/png')) {
    expect(within(row).getByTestId('attachment-grid').querySelector('img')).toHaveAttribute('src', '/api/media/small.png');
  }
});

it('shows a paused video with controls live and on replay', () => {
  for (const row of read('video/mp4')) {
    const video = row.querySelector('video');
    expect(video).toHaveAttribute('src', '/api/media/clip.mp4');
    expect(video?.controls).toBe(true);
    expect(video?.autoplay).toBe(false);
  }
});

it('names the keyboard accessible player', () => {
  for (const row of read('video/mp4')) {
    const video = row.querySelector('video');
    expect(video).toHaveAccessibleName('clip.mp4');
    expect(video?.controls).toBe(true);
    expect(video).not.toHaveAttribute('tabindex', '-1');
  }
});

it('keeps one embedded image and ignores failed reads', () => {
  for (const row of read('image/png', true)) expect(row.querySelectorAll('img')).toHaveLength(1);
  for (const row of read('video/mp4', false, false)) expect(row.querySelector('video')).toBeNull();
});
