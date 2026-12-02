import { describe, expect, it } from 'vitest';

import type { ChatWidget } from '@/workbench/chat-widgets';
import { APP_CONTROLS } from '@/workbench/controls.generated';
import type { TranscriptItem, TranscriptMessage, TranscriptTool } from '@/workbench/fold';
import { withPresented } from '@/workbench/presented';

/**
 * An action that needs the person does not act: its command prints the
 * control, and the chat draws it under the call. The agent need not paste it.
 */

const tool = (command: string, presented: ChatWidget[]): TranscriptTool => ({
  kind: 'tool', id: 't1', name: 'Bash', title: command, status: 'ok', seconds: 0, summary: null,
  parentId: null, diff: null, input: { command }, output: '', presented,
});
const drawn = (items: TranscriptItem[]) =>
  items.filter((item): item is TranscriptMessage => item.kind === 'message' && item.presentedBy === 't1').flatMap((row) => row.widgets);

const handedOver = APP_CONTROLS.flatMap((control) =>
  control.actions
    .filter((action) => action.actor !== 'agent')
    .map((action) => {
      const params = control.example as Record<string, string>;
      const command = action.command.replace(/\b[A-Z]+\b/g, (name) => params[name.toLowerCase()] ?? name);
      return [`${control.id} ${action.id}`, command, { type: 'control', control: control.id, params } as ChatWidget] as const;
    }),
);

describe('a control command draws the control it prints', () => {
  it('has actions that need the person', () => {
    expect(handedOver.length).toBeGreaterThan(0);
  });

  it.each(handedOver)('%s: %s', (_name, command, widget) => {
    expect(drawn(withPresented([tool(command, [widget])]))).toEqual([widget]);
  });

  it('draws a control shown through atelier tool', () => {
    const widget: ChatWidget = { type: 'control', control: 'plugin', params: { provider: 'claude', id: 'skilltap@market' } };
    expect(drawn(withPresented([tool('atelier tool app show plugin provider=claude id=skilltap@market', [widget])]))).toEqual([widget]);
  });
});
