import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { QuestionCard } from '@/workbench/ask-cards';
import type { TranscriptItem } from '@/workbench/use-session';

const { sendCommand } = vi.hoisted(() => ({ sendCommand: vi.fn().mockResolvedValue({}) }));
vi.mock('@/workbench/use-session', async (load) => {
  const actual = await load<typeof import('@/workbench/use-session')>();
  return { ...actual, sendCommand };
});

const request = (overrides: Partial<Extract<TranscriptItem, { kind: 'question' }>> = {}): Extract<TranscriptItem, { kind: 'question' }> => ({
  kind: 'question', id: 'request-1', blocking: true, answers: null, parentId: null, askedBy: null,
  questions: [
    {
      id: 'database', header: 'Database', prompt: 'Which database should we use?', selection: 'single',
      options: [
        { id: 'pg', label: 'Postgres', description: 'Durable relational storage.' },
        { id: 'sqlite', label: 'SQLite', description: 'A local embedded database.' },
      ],
      allowCustom: true, secret: false,
    },
    {
      id: 'checks', header: 'Checks', prompt: 'Which checks should run?', selection: 'multiple',
      options: [{ id: 'unit', label: 'Unit tests' }, { id: 'e2e', label: 'Browser tests' }],
      allowCustom: true, secret: false,
    },
  ],
  ...overrides,
});

describe('question card', () => {
  beforeEach(() => sendCommand.mockClear());

  it('a question closed with no answer says so instead of offering its form again', () => {
    render(<QuestionCard item={request({ unanswered: true })} sessionId="session-1" />);
    expect(screen.getByText('Not answered')).toBeInTheDocument();
    expect(screen.getByText('Database')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Answer' })).toBeNull();
    expect(screen.queryByRole('radio', { name: 'Postgres' })).toBeNull();
  });

  it('says a question once whose heading is the question itself', () => {
    const [database, checks] = request().questions;
    render(<QuestionCard item={request({ questions: [{ ...database, header: database.prompt }, checks] })} sessionId="session-1" />);
    expect(screen.getAllByText('Which database should we use?')).toHaveLength(1);
    expect(screen.getByText('Which checks should run?')).toBeInTheDocument();
  });

  it('an answered question keeps the note that was sent with it', () => {
    render(<QuestionCard item={request({ answers: [
      { questionId: 'database', optionIds: ['pg'], note: 'Use the managed instance' },
      { questionId: 'checks', optionIds: ['unit'] },
    ] })} sessionId="session-1" />);
    expect(screen.getByText('Answered')).toBeInTheDocument();
    expect(screen.getAllByTestId('question-note')).toHaveLength(1);
    expect(screen.getByTestId('question-note')).toHaveTextContent('Note: Use the managed instance');
  });

  it('groups vertical described choices and sends one deliberate multi-answer response with a note', async () => {
    render(<QuestionCard item={request()} sessionId="session-1" />);
    expect(screen.getByText('Durable relational storage.')).toBeInTheDocument();
    const answer = screen.getByRole('button', { name: 'Answer' });
    expect(answer).toBeDisabled();

    // One answer of several is a radio group: taking a second lets the first go.
    expect(screen.getByRole('radiogroup', { name: 'Database' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('radio', { name: 'Postgres' }));
    fireEvent.click(screen.getByRole('radio', { name: 'SQLite' }));
    expect(screen.getByRole('radio', { name: 'Postgres' })).not.toBeChecked();
    expect(screen.getByRole('radio', { name: 'SQLite' })).toBeChecked();
    fireEvent.click(screen.getByRole('checkbox', { name: 'Unit tests' }));
    fireEvent.click(screen.getByRole('checkbox', { name: 'Browser tests' }));

    const checks = screen.getByRole('group', { name: 'Checks' });
    fireEvent.click(within(checks).getByRole('button', { name: 'Add note' }));
    fireEvent.change(within(checks).getByLabelText('Note for Checks'), { target: { value: 'Run on CI' } });
    expect(answer).toBeEnabled();
    fireEvent.click(answer);

    await waitFor(() => expect(sendCommand).toHaveBeenCalledWith({
      type: 'question.answer', sessionId: 'session-1', requestId: 'request-1', response: { answers: [
        { questionId: 'database', optionIds: ['sqlite'] },
        { questionId: 'checks', optionIds: ['unit', 'e2e'], note: 'Run on CI' },
      ] },
    }));
  });

  it('keeps the canonical checkbox visual compact on coarse pointers while the whole option remains clickable', () => {
    render(<QuestionCard item={request()} sessionId="session-1" />);
    const custom = screen.getByRole('checkbox', { name: 'Custom answer' });
    expect(custom.className).toContain('!min-h-0');
    expect(custom.className).toContain('before:-inset-3.5');
    expect(screen.getByRole('radio', { name: 'Custom answer' }).className).toContain('!min-h-0');

    fireEvent.click(screen.getByText('Durable relational storage.'));
    expect(screen.getByRole('radio', { name: 'Postgres' })).toBeChecked();
  });

  it('makes the custom answer one of a single question\'s choices, taken by typing into it', () => {
    render(<QuestionCard item={request()} sessionId="session-1" />);
    fireEvent.click(screen.getByRole('radio', { name: 'Postgres' }));
    fireEvent.change(screen.getAllByLabelText('Custom answer text')[0]!, { target: { value: 'DuckDB' } });
    expect(screen.getByRole('radio', { name: 'Custom answer' })).toBeChecked();
    expect(screen.getByRole('radio', { name: 'Postgres' })).not.toBeChecked();
  });

  it('lets typing activate the custom row and keeps secret resolved text masked', async () => {
    const item = request({ questions: [{
      id: 'token', header: 'Token', prompt: 'Supply it', selection: 'text', options: [], allowCustom: true, secret: true,
    }] });
    const { rerender } = render(<QuestionCard item={item} sessionId="session-1" />);
    const input = screen.getByLabelText('Answer');
    expect(input).toHaveAttribute('type', 'password');
    fireEvent.change(input, { target: { value: 'sensitive' } });
    fireEvent.click(screen.getByRole('button', { name: 'Answer' }));
    await waitFor(() => expect(sendCommand).toHaveBeenCalled());

    rerender(<QuestionCard item={{ ...item, answers: [{ questionId: 'token', optionIds: [], customText: 'sensitive' }] }} sessionId="session-1" />);
    expect(screen.queryByText('sensitive')).not.toBeInTheDocument();
    expect(screen.getByText(/••••/)).toBeInTheDocument();
  });
});
