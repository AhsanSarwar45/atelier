import { useState } from 'react';

import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { ConfirmDialog } from '@/components/ui/confirm-dialog';

const words = { title: 'Discard changes?', description: 'This can’t be undone.', action: 'Discard' };

function Asked({ onConfirm = () => {}, ...rest }: Partial<Parameters<typeof ConfirmDialog>[0]>) {
  const [open, setOpen] = useState(true);
  return <ConfirmDialog {...words} open={open} onOpenChange={setOpen} onConfirm={onConfirm} {...rest} />;
}

const button = (name: string) => screen.getByRole('button', { name });

describe('a confirmation', () => {
  it('asks its question, with the focus on the harmless button', () => {
    render(<Asked />);
    expect(screen.getByRole('alertdialog', { name: words.title })).toHaveAccessibleDescription(words.description);
    expect(button('Cancel')).toHaveFocus();
  });

  it('puts the focus on the action when it is the harmless one', () => {
    render(<Asked focus="action" />);
    expect(button('Discard')).toHaveFocus();
  });

  it('does it once and closes', () => {
    const onConfirm = vi.fn();
    render(<Asked onConfirm={onConfirm} />);
    fireEvent.click(button('Discard'));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it.each([
    ['Cancel', () => fireEvent.click(button('Cancel'))],
    ['Escape', () => fireEvent.keyDown(screen.getByRole('alertdialog'), { key: 'Escape' })],
  ])('closes on %s without doing it', (_, leave) => {
    const onConfirm = vi.fn();
    render(<Asked onConfirm={onConfirm} />);
    leave();
    expect(onConfirm).not.toHaveBeenCalled();
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('stays open for an action that takes a moment, and shows why it failed', () => {
    const { rerender } = render(<Asked keepOpen />);
    fireEvent.click(button('Discard'));
    expect(screen.getByRole('alertdialog')).toBeInTheDocument();
    rerender(<Asked keepOpen error="The disk is full" />);
    expect(screen.getByRole('alert')).toHaveTextContent('The disk is full');
  });

  it('cannot be left while the action runs', () => {
    render(<Asked keepOpen busy />);
    expect(button('Cancel')).toBeDisabled();
    expect(button('Discard')).toBeDisabled();
    fireEvent.keyDown(screen.getByRole('alertdialog'), { key: 'Escape' });
    expect(screen.getByRole('alertdialog')).toBeInTheDocument();
  });

  it('is opened by its own trigger', () => {
    render(<ConfirmDialog {...words} onConfirm={() => {}} trigger={<button type="button">Clear</button>} />);
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.click(button('Clear'));
    expect(screen.getByRole('alertdialog')).toBeInTheDocument();
  });
});
