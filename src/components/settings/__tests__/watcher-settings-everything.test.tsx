/**
 * Settings > Watchers: every part of a watcher's behaviour is a setting of
 * its preset. The kind only gives the defaults: when it runs (events, timer,
 * tool calls, cooldown, report wait), where and when its notes go, how much
 * it reads, its model call timeout, when it pauses, what it remembers, and
 * whether the outcome judge and the Scribe's "why did it fail" questions run.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { runsSummary, WatcherPresetsSettings, type WatcherPreset } from '@/components/settings/watcher-presets-settings';

const VERIFICATION: WatcherPreset = {
  id: 'verification',
  name: 'Verification guard',
  prompt: 'You are the verification guard.',
  scope: 'tree',
  kind: 'guard',
  triggers: { events: ['turn-end', 'worker-report'], intervalSeconds: 300, toolCalls: 0, cooldownSeconds: 120, reportWaitSeconds: 180 },
  returns: ['concerns'],
  builtIn: true,
  savedIn: null,
  replaces: null,
};

let saved: Record<string, WatcherPreset> = {};

vi.mock('@/lib/api', () => ({
  request: async (_path: string, init: { body: string }) => {
    const ask = JSON.parse(init.body);
    if (ask.action === 'preset.save') saved[ask.preset.id] = { ...ask.preset, builtIn: false, savedIn: ask.scope };
    const own = saved.verification;
    return new Response(JSON.stringify({ ok: true, presets: [own ? { ...own, replaces: VERIFICATION } : VERIFICATION] }), { status: 200 });
  },
}));

beforeEach(() => {
  saved = {};
});
afterEach(cleanup);

async function openVerification() {
  render(<WatcherPresetsSettings projectId="p1" />);
  fireEvent.click(await screen.findByRole('button', { name: /Verification guard/ }));
  await screen.findByLabelText('Prompt');
}

const checked = (label: string) => screen.getByLabelText(label).getAttribute('data-state');
const value = (label: string) => (screen.getByLabelText(label) as HTMLInputElement).value;

it('shows when the watcher runs as settings it can change', async () => {
  await openVerification();
  expect(checked('When a turn ends')).toBe('checked');
  expect(checked('When a worker reports')).toBe('checked');
  expect(checked('When a compaction starts')).toBe('unchecked');
  expect(checked('When the chat stops')).toBe('unchecked');
  expect(value('Every')).toBe('5');
  expect(value('After')).toBe('0');
  expect(value('Report wait')).toBe('180');
});

it('saves the events, timer, tool calls and report wait it is given', async () => {
  await openVerification();
  fireEvent.click(screen.getByLabelText('When a compaction starts'));
  fireEvent.change(screen.getByLabelText('Every'), { target: { value: '2' } });
  fireEvent.change(screen.getByLabelText('After'), { target: { value: '20' } });
  fireEvent.change(screen.getByLabelText('Report wait'), { target: { value: '60' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  expect(saved.verification.triggers).toEqual({
    events: ['turn-end', 'worker-report', 'compaction'], intervalSeconds: 120, toolCalls: 20, cooldownSeconds: 120, reportWaitSeconds: 60,
  });
});

it('saves where and when notes go, the run limits, and the judge and ask-why switches', async () => {
  await openVerification();
  fireEvent.click(screen.getByRole('radio', { name: 'The chat itself' }));
  fireEvent.click(screen.getByRole('radio', { name: 'When its turn ends' }));
  fireEvent.click(screen.getByLabelText('Urgent stops'));
  fireEvent.click(screen.getByRole('button', { name: /Advanced/ }));
  fireEvent.change(screen.getByLabelText('Activity read'), { target: { value: '5000' } });
  fireEvent.change(screen.getByLabelText('Tool output kept'), { target: { value: '300' } });
  fireEvent.change(screen.getByLabelText('Requests read'), { target: { value: '2000' } });
  fireEvent.change(screen.getByLabelText('Model call timeout'), { target: { value: '90' } });
  fireEvent.change(screen.getByLabelText('Pause after failed runs'), { target: { value: '5' } });
  fireEvent.change(screen.getByLabelText('Facts remembered'), { target: { value: '10' } });
  fireEvent.change(screen.getByLabelText('Notes remembered'), { target: { value: '4' } });
  fireEvent.click(screen.getByLabelText('Outcome judge'));
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('status');
  const preset = saved.verification as WatcherPreset & Record<string, unknown>;
  expect(preset.delivery).toEqual({ notesTo: 'chat', when: 'turn-end', urgent: false });
  expect(preset.limits).toEqual({
    readChars: 5000, toolOutputChars: 300, askedChars: 2000, callTimeoutSeconds: 90, pauseAfterFailures: 5, memoryFacts: 10, memoryThreads: 4,
  });
  expect(preset.judge).toBe(false);
});

it('refuses a watcher with nothing to start it', async () => {
  await openVerification();
  fireEvent.click(screen.getByLabelText('When a turn ends'));
  fireEvent.click(screen.getByLabelText('When a worker reports'));
  fireEvent.change(screen.getByLabelText('Every'), { target: { value: '0' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Choose at least one event, a timer or a tool-call count');
  expect(saved).toEqual({});
});

it("summarises when a watcher runs from its own triggers, not its kind", () => {
  expect(runsSummary('guard', { events: ['turn-end'], intervalSeconds: 300, toolCalls: 20 })).toBe('Guard · turn end · every 5 min · every 20 tool calls');
  expect(runsSummary('scribe', { events: ['compaction', 'stopped'], intervalSeconds: 600, toolCalls: 0 })).toBe('Scribe · compaction · chat stopped · every 10 min');
  expect(runsSummary('guard', { events: [], intervalSeconds: 0, toolCalls: 30 })).toBe('Guard · every 30 tool calls');
});
