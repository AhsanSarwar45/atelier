import { vi } from 'vitest';

// jsdom has neither a compositor nor a media decoder. Keep effects active until
// the test advances them so interruptions can be exercised without a real timer.
export function mediaFrames({ reduced = false, decoded = true } = {}) {
  vi.stubGlobal('matchMedia', (media: string) => ({
    media, matches: reduced && media.includes('prefers-reduced-motion'),
    addEventListener() {}, removeEventListener() {},
  }));
  vi.spyOn(HTMLImageElement.prototype, 'complete', 'get').mockReturnValue(decoded);
  vi.spyOn(HTMLImageElement.prototype, 'naturalWidth', 'get').mockReturnValue(decoded ? 640 : 0);
  vi.spyOn(HTMLImageElement.prototype, 'naturalHeight', 'get').mockReturnValue(decoded ? 360 : 0);
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(decoded ? 640 : 0);
  vi.spyOn(HTMLVideoElement.prototype, 'videoHeight', 'get').mockReturnValue(decoded ? 360 : 0);
  vi.spyOn(HTMLMediaElement.prototype, 'readyState', 'get').mockReturnValue(decoded ? 2 : 0);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(
    (() => ({ drawImage() {} })) as unknown as typeof HTMLCanvasElement.prototype.getContext,
  );
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    if (this.closest('[role="dialog"], [aria-label="Video player"]')) return new DOMRect(20, 10, 800, 450);
    const left = this.closest('[aria-label="Watched"]') ? 400 : 80;
    return new DOMRect(left, 250, 240, 135);
  });

  const active = new Set<Animation>();
  const original = Element.prototype.animate;
  Element.prototype.animate = function (frames, options) {
    const animation = new EventTarget() as Animation;
    const end = (type: 'cancel' | 'finish') => {
      if (!active.delete(animation)) return;
      const event = new Event(type) as AnimationPlaybackEvent;
      animation.dispatchEvent(event);
      if (type === 'finish') animation.onfinish?.(event);
      else animation.oncancel?.(event);
    };
    Object.assign(animation, {
      effect: { target: this, getKeyframes: () => frames, getTiming: () => options },
      cancel: () => end('cancel'), finish: () => end('finish'),
    });
    active.add(animation);
    return animation;
  };
  return {
    effects: (ms: number) => Array.from(active).filter(effect => effect.effect!.getTiming().duration === ms),
    finish() { for (const animation of Array.from(active)) animation.finish(); },
    restore() {
      Element.prototype.animate = original;
      for (const animation of Array.from(active)) animation.cancel();
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    },
  };
}
