import { describe, expect, it } from 'vitest';

import type { ChatWidget } from '@/workbench/chat-widgets';
import type { TranscriptItem, TranscriptMessage, TranscriptTool } from '@/workbench/fold';
import { withPresented } from '@/workbench/presented';

/**
 * An agent asking for root access prints the request card, and the chat draws
 * it under the call; the agent does not paste it.
 */

const tool = (command: string, presented: ChatWidget[]): TranscriptTool => ({
  kind: 'tool', id: 't1', name: 'Bash', title: command, status: 'ok', seconds: 0, summary: null,
  parentId: null, diff: null, input: { command }, output: '', presented,
});
const drawn = (items: TranscriptItem[]) =>
  items.filter((item): item is TranscriptMessage => item.kind === 'message' && item.presentedBy === 't1').flatMap((row) => row.widgets);

const card = { type: 'root-grant', id: 'g1' } as unknown as ChatWidget;

describe('a root access request draws its card', () => {
  it.each([
    'atelier sudo request <<< \'{"title":"Fix audio"}\'',
    'atelier sudo extend g1 <<< \'{"packages":{"install":["alsa-ucm"]}}\'',
  ])('%s', (command) => {
    expect(drawn(withPresented([tool(command, [card])]))).toEqual([card]);
  });
});
