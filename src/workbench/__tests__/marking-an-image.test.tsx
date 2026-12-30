/**
 * The parts of drawing on an image that need no canvas: the size of the brush,
 * what counts as a mark, and what the marked file is called. The drawing itself
 * is tested in a browser (tests/e2e/marking-an-image.spec.ts).
 */
import { useState } from 'react';

import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { imageFileName } from '@/workbench/image-file';
import { isDrawn, type Mark } from '@/workbench/markup';
import { SizeSlider } from '@/workbench/size-slider';

function Brush({ from = 50 }: { from?: number }) {
  const [level, setLevel] = useState(from);
  return <SizeSlider label="Pen size" level={level} size={level / 2} colour="#f00" onLevel={setLevel} />;
}

/** The slider, on a line that is 200 pixels tall: 2 pixels for each level. */
function draw(from?: number) {
  render(<Brush from={from} />);
  const slider = screen.getByRole('slider', { name: 'Pen size' });
  (slider.firstElementChild as HTMLElement).getBoundingClientRect = () => new DOMRect(0, 100, 48, 200);
  return { slider, level: () => Number(slider.getAttribute('aria-valuenow')) };
}

describe('the brush’s size', () => {
  it('follows a finger, and does not jump when the knob is taken off its middle', () => {
    const { slider, level } = draw(50);
    fireEvent.pointerDown(slider, { button: 0, pointerId: 1, clientY: 192 });
    expect(level(), 'the knob is at 200').toBe(50);
    fireEvent.pointerMove(slider, { pointerId: 1, clientY: 152 });
    expect(level()).toBe(70);
    fireEvent.pointerMove(slider, { pointerId: 1, clientY: -500 });
    expect(level()).toBe(100);
    fireEvent.pointerUp(slider, { pointerId: 1 });
    fireEvent.pointerMove(slider, { pointerId: 1, clientY: 200 });
    expect(level(), 'nothing holds it').toBe(100);
  });

  it('goes to where the line is pressed', () => {
    const { slider, level } = draw(50);
    fireEvent.pointerDown(slider, { button: 0, pointerId: 1, clientY: 280 });
    expect(level()).toBe(10);
  });

  it('shows the real size and colour while it changes', () => {
    const { slider } = draw(50);
    expect(screen.queryByTestId('markup-size-shown')).toBeNull();
    fireEvent.keyDown(slider, { key: 'ArrowUp' });
    expect(screen.getByTestId('markup-size-shown')).toHaveStyle({ width: '27.5px', height: '27.5px', background: '#f00' });
  });

  it.each([['ArrowUp', 55], ['ArrowDown', 45], ['PageUp', 70], ['PageDown', 30], ['Home', 0], ['End', 100]])('takes %s', (key, to) => {
    const { slider, level } = draw(50);
    fireEvent.keyDown(slider, { key });
    expect(level()).toBe(to);
  });
});

describe('a mark', () => {
  const mark = (tool: Mark['tool'], ...points: Mark['points']): Mark => ({ tool, color: '#f00', width: 4, points });
  it('can be a dot from the pen, and not a shape without a size', () => {
    expect(isDrawn(mark('pen', { x: 1, y: 1 }))).toBe(true);
    expect(isDrawn(mark('pen'))).toBe(false);
    expect(isDrawn(mark('arrow', { x: 1, y: 1 }, { x: 1, y: 1 }))).toBe(false);
    expect(isDrawn(mark('arrow', { x: 1, y: 1 }, { x: 9, y: 1 }))).toBe(true);
  });
});

describe('the name of an image’s file', () => {
  it.each([
    ['front.jpg', 'image/jpeg', 'front.jpg'],
    ['Front.JPEG', 'image/jpeg', 'Front.JPEG'],
    ['shots/front.heic', 'image/png', 'front.png'],
    ['The sign, before and after', 'image/png', 'The-sign-before-and-after.png'],
    ['', 'image/webp', 'image.webp'],
    ['store sign', 'image/svg+xml', 'store-sign.svg'],
  ])('%s as %s is %s', (said, type, name) => expect(imageFileName(said, type)).toBe(name));
});
