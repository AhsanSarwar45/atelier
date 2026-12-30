/**
 * An answer's button never holds a whole command. How far an answer reaches,
 * and the end of a long one, are in its tooltip.
 */
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';

import { PermissionCard } from '@/workbench/ask-cards';
import type { AskOption } from '@/workbench/protocol';

const COMMAND = `cd /work && ${'npm run build && '.repeat(20)}npm test`;

const draw = (option: Partial<AskOption>) => render(
  <PermissionCard
    sessionId="s" askId="a" title={COMMAND} toolName={COMMAND} chosen={null}
    options={[{ id: 'always', kind: 'allow_always', label: 'Always allow this command', ...option }]}
  />
);

/** jsdom lays nothing out, so the hover arrives as the event the browser would send. */
const hover = (over: HTMLElement) => fireEvent.pointerMove(over, { pointerType: 'mouse' });

it('says how far the answer reaches in its tooltip', async () => {
  draw({ description: 'In this project, with full access' });
  hover(screen.getByRole('button', { name: 'Always allow this command' }));
  expect(await screen.findByRole('tooltip')).toHaveTextContent('In this project, with full access');
});

it('says all of an answer that does not fit its button', async () => {
  draw({ label: `Yes, always allow ${COMMAND}` });
  hover(screen.getByTestId('permission-always'));
  expect(await screen.findByRole('tooltip')).toHaveTextContent(`Yes, always allow ${COMMAND}`);
});

it('has no tooltip that repeats a short answer', async () => {
  draw({});
  hover(screen.getByTestId('permission-always'));
  await new Promise((done) => setTimeout(done, 400));
  expect(screen.queryByRole('tooltip')).toBeNull();
});
