/**
 * A message box holds only text. Every widget (a root access grant, a chart,
 * a control, a task card) is a card of its own in the conversation, never a
 * card inside the gray message box, whether a command printed it or the agent
 * wrote it into a reply.
 */
import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import { widgetBlock, type ChatWidget } from '@/workbench/chat-widgets';
import { makeTask } from '@/workbench/tasks/__tests__/fixtures';
import { TranscriptRow } from '@/workbench/transcript-rows';
import type { TranscriptItem } from '@/workbench/use-session';

vi.mock('@/workbench/live', async (original) => ({
  ...(await original<typeof import('@/workbench/live')>()),
  useLiveSessions: () => [],
}));
vi.mock('@/workbench/use-session', async (original) => ({
  ...(await original<typeof import('@/workbench/use-session')>()),
  sendCommand: () => new Promise(() => {}),
}));
vi.mock('next/navigation', () => ({
  useSearchParams: () => new URLSearchParams(),
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), back: vi.fn() }),
  usePathname: () => '/project',
}));

const MENTIONS: Mentions = { split: (text) => [{ kind: 'text', text }] };
const MESSAGE_BOX = 'bg-muted/40';

const WIDGETS: Array<[string, ChatWidget]> = [
  ['root access grant', { type: 'root-grant', id: 'g-1' } as ChatWidget],
  ['chart', { type: 'chart', chart: 'bar', title: 'Load', series: [{ name: 'ms' }], data: [{ label: 'a', values: [1] }] }],
  ['task card', { type: 'task', event: 'start', task: makeTask({ status: 'in_progress' }) } as ChatWidget],
  ['settings control', { type: 'control', control: 'mcp.server', params: { provider: 'claude', id: 'skilltap' } }],
  ['metrics', { type: 'metrics', title: 'Build', items: [{ label: 'Time', value: '4 s' }] }],
  ['progress', { type: 'progress', title: 'Upload', items: [{ label: 'Files', value: 3, max: 9 }] }],
  ['timeline', { type: 'timeline', title: 'Steps', items: [{ label: 'Built', status: 'done' }] }],
  ['table', { type: 'table', title: 'Ports', columns: ['Name', 'Port'], rows: [['web', '3000']] }],
];

const row = (text: string, widgets: ChatWidget[], over: Partial<Extract<TranscriptItem, { kind: 'message' }>> = {}): TranscriptItem =>
  ({ kind: 'message', id: 'm', role: 'assistant', text, images: [], widgets, done: true, parentId: null, ...over }) as TranscriptItem;

const draw = (item: TranscriptItem) => render(<TranscriptRow item={item} sessionId="s" mentions={MENTIONS} onLook={() => {}} />);

/** Whether any element around the widget draws the message box. */
function insideMessageBox(widget: HTMLElement): boolean {
  for (let at = widget.parentElement; at; at = at.parentElement) {
    if (at.className.includes(MESSAGE_BOX)) return true;
  }
  return false;
}

describe('a widget in a chat stands alone', () => {
  for (const [name, widget] of WIDGETS) {
    it(`a ${name} a command printed has no message box around it`, () => {
      draw(row(widgetBlock(widget)!, [widget], { presentedBy: 'tool-1' }));
      const drawn = screen.getAllByTestId(/^(chat-widget|task-event)$/)[0]!;
      expect(insideMessageBox(drawn)).toBe(false);
    });

    it(`a ${name} written into a reply sits outside the reply's message box`, () => {
      draw(row(`Here it is.\n\n${widgetBlock(widget)!}\n\nThat is all.`, [widget]));
      const drawn = screen.getAllByTestId(/^(chat-widget|task-event)$/)[0]!;
      expect(insideMessageBox(drawn)).toBe(false);
      expect(screen.getByText('Here it is.').closest(`[class*="${MESSAGE_BOX}"]`)).not.toBeNull();
      expect(screen.getByText('That is all.').closest(`[class*="${MESSAGE_BOX}"]`)).not.toBeNull();
    });
  }
});
