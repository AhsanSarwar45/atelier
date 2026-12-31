import { useLayoutEffect } from 'react';

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { SettingsScreen } from '@/components/settings/settings-screen';
import { useLeftRail, useRightRail } from '@/workbench/chat-right-rail';
import { changePreference } from '@/workbench/device-preferences';
import { ImageViewer } from '@/workbench/image-viewer';

vi.mock('next/navigation', () => ({ useRouter: () => ({}), useSearchParams: () => new URLSearchParams() }));

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('draws saved panel widths before the first paint', () => {
  localStorage.setItem('workbench.left-rail', '0');
  localStorage.setItem('workbench.right-rail', '0');
  const states: string[] = [];
  function Panels() {
    const [left] = useLeftRail();
    const [right] = useRightRail();
    useLayoutEffect(() => { states.push([left, right].join('/')); });
    return <output>{String(left || right)}</output>;
  }
  render(<Panels />);
  expect(screen.getByRole('status')).toHaveTextContent('false');
  expect(states[0], 'saved panels started open').toBe('false/false');
});

it('applies device layout changes after restoring the saved panels', async () => {
  localStorage.setItem('workbench.left-rail', '0');
  localStorage.setItem('workbench.right-rail', '1');
  function Panels() {
    const [left] = useLeftRail();
    const [right] = useRightRail();
    return <output>{String(left)}/{String(right)}</output>;
  }
  render(<Panels />);
  expect(screen.getByRole('status')).toHaveTextContent('false/true');
  await act(async () => { await changePreference('chat.layout', { left: true, right: false }, null); });
  expect(screen.getByRole('status')).toHaveTextContent('true/false');
});

it('keeps a settings search result in view when its section opens', () => {
  // Supply the layout that jsdom lacks. The result is below the fold.
  vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([new DOMRect(0, 900, 80, 30)] as unknown as DOMRectList);
  vi.spyOn(Element.prototype, 'scrollIntoView').mockImplementation(function (this: Element) {
    const body = this.closest('main');
    if (body && this.textContent === 'Project tags') body.scrollTop = 551;
  });
  const sections = [{ id: 'general', label: 'General', group: 'App' }, { id: 'accounts', label: 'Accounts', group: 'App' }];
  const props = { title: 'Settings', backHref: '/', sections, onOpen() {}, onHit() {} };
  const { rerender } = render(<SettingsScreen {...props} section="accounts">Accounts</SettingsScreen>);
  rerender(<SettingsScreen {...props} section="general" find="Project tags"><section><h2>Project tags</h2></section></SettingsScreen>);
  expect(screen.getByText('Project tags').closest('section')).toHaveFocus();
  expect(screen.getByTestId('settings-body').scrollTop, 'settings reset the search position').toBe(551);
});

function zoomFrame(layer: HTMLElement, transform: string) {
  // The browser is partway from 100% to 150%. Its computed transform
  // includes the animation until it is cancelled.
  let animating = false;
  layer.animate = () => {
    animating = true;
    return { cancel() { animating = false; } } as Animation;
  };
  const style = window.getComputedStyle;
  vi.spyOn(window, 'getComputedStyle').mockImplementation((node, pseudo) => {
    const result = style(node, pseudo);
    if (node === layer && animating) result.transform = transform;
    return result;
  });
  fireEvent.click(screen.getByRole('button', { name: 'Zoom in' }));
  return () => animating;
}

it('keeps the displayed image scale on pointer down during zoom', () => {
  render(<ImageViewer image={{ mime: 'image/png', dataUrl: 'data:image/png;base64,image', alt: 'Diagram' }} onClose={() => {}} />);
  const viewport = screen.getByTestId('image-zoom-viewport');
  const layer = screen.getByTestId('image-transform');
  Object.assign(viewport, { setPointerCapture() {}, releasePointerCapture() {} });
  const animating = zoomFrame(layer, 'matrix(1.125, 0, 0, 1.125, 0, 0)');
  const scale = () => animating() ? 1.125 : Number(layer.dataset.scale);
  expect(scale()).toBe(1.125);
  fireEvent.pointerDown(viewport, { pointerId: 1, clientX: 130, clientY: 90 });
  expect(scale(), 'image jumped to the zoom target on press').toBe(1.125);
  fireEvent.pointerDown(viewport, { pointerId: 2, clientX: 230, clientY: 90 });
  fireEvent.pointerMove(viewport, { pointerId: 2, clientX: 330, clientY: 90 });
  expect(scale()).toBe(2.25);
});

it.each(['pan', 'wheel'])('starts a comparison %s from the displayed position', gesture => {
  const side = { mime: 'image/png', dataUrl: 'data:image/png;base64,image', alt: 'Diagram' };
  render(<ImageViewer image={{ mode: 'side_by_side', before: side, after: side }} onClose={() => {}} />);
  const viewport = screen.getByTestId('comparison-zoom-viewport-1');
  const layers = [0, 1].map(index => screen.getByTestId('comparison-transform-' + index));
  zoomFrame(layers[0], 'matrix3d(1.125,0,0,0,0,1.125,0,0,0,0,1,0,7,-9,0,1)');
  if (gesture === 'pan') {
    fireEvent.pointerDown(viewport, { pointerId: 1, clientX: 100, clientY: 50 });
    fireEvent.pointerMove(viewport, { pointerId: 1, clientX: 101, clientY: 52 });
    for (const layer of layers) {
      expect(layer.dataset.panX).toBe('8');
      expect(layer.dataset.panY).toBe('-7');
    }
  } else {
    fireEvent.wheel(viewport, { deltaY: -100, clientX: 0, clientY: 0 });
    for (const layer of layers) expect(Number(layer.dataset.scale)).toBeCloseTo(1.125 * Math.exp(0.22));
  }
});
