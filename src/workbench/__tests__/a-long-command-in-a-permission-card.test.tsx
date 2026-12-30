/**
 * A permission for a long command.
 *
 * Some agents name a permission after the whole command. One that wrote a file
 * into its command filled several screens of the chat, once it was answered and
 * before.
 */
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { PermissionCard } from '@/workbench/ask-cards';
import type { AskOption } from '@/workbench/protocol';

vi.mock('@/workbench/use-session', async (real) => ({
  ...(await real<typeof import('@/workbench/use-session')>()),
  sendCommand: vi.fn(async () => ({})),
}));

const OPTIONS: AskOption[] = [
  { id: 'allow', label: 'Allow', kind: 'allow_once' },
  { id: 'deny', label: 'Deny', kind: 'reject_once' },
];
const SCRIPT = ["notes add <<'EOF'", ...Array.from({ length: 170 }, (_, i) => `line ${i + 1} of the note`), 'EOF'].join('\n');

function card(title: string, given: Partial<Parameters<typeof PermissionCard>[0]> = {}) {
  render(<PermissionCard sessionId="chat-1" askId="ask-1" title={title} toolName={title} options={OPTIONS} chosen={null} {...given} />);
  return screen.getByTestId('permission-card');
}
const settled = { chosen: 'allow', chosenBy: 'atelier' } as const;
const fold = () => screen.queryByRole('button', { name: /Approved automatically/ });

describe('an answered permission', () => {
  it('shows the first line of a long command', () => {
    const drawn = card(SCRIPT, settled);
    expect(drawn).toHaveTextContent("Approved automatically · notes add <<'EOF'");
    expect(drawn.textContent).not.toContain('line 170 of the note');
  });

  it('opens the whole command from the keyboard and closes it again', () => {
    const drawn = card(SCRIPT, settled);
    const line = fold();
    expect(line, 'a button that opens the command').not.toBeNull();
    expect(line).toHaveAttribute('aria-expanded', 'false');
    line!.focus();
    expect(line).toHaveFocus();
    fireEvent.click(line!);
    expect(line).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByTestId('permission-asked-for').textContent).toBe(SCRIPT);
    fireEvent.click(line!);
    expect(drawn.textContent).not.toContain('line 170 of the note');
  });

  it('folds a long command of one line', () => {
    const long = `rg -n "${'word|'.repeat(80)}end" src`;
    const drawn = card(long, settled);
    expect(fold(), 'a button that opens the command').not.toBeNull();
    fireEvent.click(fold()!);
    expect(drawn).toHaveTextContent('end" src');
    expect(screen.getByTestId('permission-asked-for').textContent).toBe(long);
  });

  it('folds the commands of a repository under what was asked', () => {
    const drawn = card('Notes CLI runs these commands without asking.\n.mcp.json: notes serve', { ...settled, toolName: 'commands from this repository' });
    expect(drawn).toHaveTextContent('commands from this repository');
    expect(drawn.textContent).not.toContain('notes serve');
    fireEvent.click(fold()!);
    expect(drawn).toHaveTextContent('.mcp.json: notes serve');
  });

  it('shows a short name as it is, with nothing to open', () => {
    expect(card('Edit notes.txt', settled)).toHaveTextContent(/^Approved automatically · Edit notes\.txt$/);
    expect(fold()).toBeNull();
  });
});

describe('a permission that is asked', () => {
  it('asks with the first line and shows the whole command in a box that scrolls', () => {
    const drawn = card(SCRIPT);
    expect(screen.getByTestId('permission-title').textContent).toBe("Allow notes add <<'EOF'?");
    const whole = screen.getByTestId('permission-asked-for');
    expect(whole.textContent).toBe(SCRIPT);
    expect(whole.closest('.overflow-auto')).not.toBeNull();
    expect(drawn).toHaveTextContent('Deny');
  });

  it('asks for a short name as it is, once', () => {
    expect(card('Edit notes.txt').textContent).toBe('Allow Edit notes.txt?AllowDeny');
    expect(screen.queryByTestId('permission-asked-for')).toBeNull();
  });
});
