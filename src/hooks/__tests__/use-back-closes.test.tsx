import { act, render, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { useBackCloses } from '@/hooks/use-back-closes';

let goBack: () => void;
const onBack = vi.fn<() => boolean>();

function Window() {
  goBack = useBackCloses(onBack);
  return null;
}

/** jsdom goes back a moment later, as a browser does. */
async function back(go = () => window.history.back()) {
  const calls = onBack.mock.calls.length;
  act(go);
  await waitFor(() => expect(onBack.mock.calls.length).toBe(calls + 1));
}

beforeEach(() => {
  onBack.mockReset();
  window.history.replaceState({ page: 1 }, '');
});

describe('a window with its own history entry', () => {
  it('keeps the page’s own state in the entry, and adds only one', () => {
    const before = window.history.length;
    const { rerender } = render(<Window />);
    rerender(<Window />);
    expect(window.history.length).toBe(before + 1);
    expect(window.history.state).toEqual({ page: 1 });
  });

  it('closes on Back, and on its own button', async () => {
    onBack.mockReturnValue(true);
    render(<Window />);
    await back(() => goBack());
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it('goes back once when its button is pressed twice', () => {
    const goes = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    render(<Window />);
    goBack();
    goBack();
    expect(goes).toHaveBeenCalledTimes(1);
    // It stayed open, so its button works again.
    window.dispatchEvent(new PopStateEvent('popstate'));
    goBack();
    expect(goes).toHaveBeenCalledTimes(2);
    goes.mockRestore();
  });

  it('is asked again on the next Back when it stayed open', async () => {
    onBack.mockReturnValue(false);
    render(<Window />);
    const length = window.history.length;
    await back();
    await back();
    expect(window.history.length, 'the entry is there again').toBe(length);
  });
});
