import { createRef } from 'react';

import { fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { TooltipProvider } from '@/components/ui/tooltip';
import { AttachButton } from '@/workbench/attach-button';

afterEach(() => vi.unstubAllGlobals());

/** Draws the button and its three inputs. Returns which of the inputs were opened. */
function draw(touch: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: touch && query.includes('coarse'), media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {},
  }));
  const inputs = { camera: createRef<HTMLInputElement>(), gallery: createRef<HTMLInputElement>(), files: createRef<HTMLInputElement>() };
  const opened: string[] = [];
  render(
    <TooltipProvider>
      {Object.entries(inputs).map(([name, ref]) => <input key={name} type="file" ref={ref} onClick={() => opened.push(name)} />)}
      <AttachButton {...inputs} />
    </TooltipProvider>,
  );
  return opened;
}

const button = () => screen.getByRole('button', { name: 'Attach an image or a file' });

describe('the attachment button', () => {
  it.each([['Camera', 'camera'], ['Gallery', 'gallery'], ['Files', 'files']])('has %s on a phone', async (name, input) => {
    const opened = draw(true);
    fireEvent.keyDown(button(), { key: 'Enter' });
    const item = await screen.findByRole('menuitem', { name });
    expect(item.querySelector('svg'), 'the item has no icon').not.toBeNull();
    fireEvent.click(item);
    expect(opened).toEqual([input]);
  });

  it('opens the files at once on a computer', () => {
    const opened = draw(false);
    fireEvent.click(button());
    expect(screen.queryByRole('menu')).toBeNull();
    expect(opened).toEqual(['files']);
  });
});
