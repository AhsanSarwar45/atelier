import { useCallback, useContext, useLayoutEffect, useRef, useState, type MouseEvent } from 'react';

import { animateAction, cancelOverlay, motionAllowed, playExit } from '@/lib/interaction-motion';
import { captureMedia, mediaTransform, positionFrame, visibleBox, type Media } from '@/lib/media-motion';
import { ChatMotion } from '@/workbench/chat-motion';

export function useThumbnailSource() {
  const chat = useContext(ChatMotion);
  return (event: MouseEvent<HTMLElement>) => {
    if (chat) chat.thumbnail.current = event.detail && motionAllowed() ? event.currentTarget.querySelector('img,video') : null;
  };
}

// A video tile seeks to its first frame with #t=0.1. Resolve the current
// attachment within the group the user opened, even after stepping.
function sourceOf(first: Media | null, src: string) {
  if (!first?.isConnected || !src) return;
  const matches = (node: Media) => {
    const url = node.getAttribute('src');
    return url === src || (node instanceof HTMLVideoElement && url === `${src}#t=0.1`);
  };
  if (matches(first)) return first;
  const group = first.closest('[data-attachment-group]');
  if (group) return Array.from(group.querySelectorAll<Media>('img,video')).find(matches);
}

export function useAttachmentMotion(src: string) {
  const chat = useContext(ChatMotion);
  const [first] = useState(() => chat?.thumbnail.current ?? null);
  const current = useRef<Media | null>(null);
  const entered = useRef(false);
  const previous = useRef<{ canvas: HTMLCanvasElement; box: DOMRect; opacity: number }>();
  const effect = useRef<Animation>();

  const cancel = useCallback(() => {
    effect.current?.cancel();
    effect.current = undefined;
    previous.current?.canvas.remove();
    previous.current = undefined;
  }, []);
  useLayoutEffect(() => {
    if (chat) chat.thumbnail.current = null;
    return cancel;
  }, [chat, cancel]);

  function step(pointer: boolean) {
    entered.current = true;
    const media = current.current;
    if (!pointer || !media) return cancel();
    // Sample the opening animation and the panned viewport before cancelling
    // or switching files. A fixed snapshot no longer has the viewport's clip.
    const box = visibleBox(media);
    const canvas = box && captureMedia(media, box);
    if (!box || !canvas) return cancel();
    const opacity = Number(getComputedStyle(media).opacity || 1);
    const clip = media.closest('[data-zoom-viewport]')?.getBoundingClientRect();
    if (clip) {
      const edges = [clip.top - box.top, box.right - clip.right, box.bottom - clip.bottom, clip.left - box.left];
      canvas.style.clipPath = `inset(${edges.map(edge => Math.max(0, edge) + 'px').join(' ')})`;
    }
    cancel();
    previous.current = { canvas, box, opacity };
  }

  // A Radix portal can mount after the viewer. Start only when the media
  // has a box. No animation owns or replaces the actual media element.
  const open = useCallback((node: Media | null) => {
    current.current = node;
    if (!node) return;
    if (previous.current) {
      const { canvas, box, opacity } = previous.current;
      const dialog = node.closest('[role="dialog"]');
      if (!dialog || !motionAllowed()) {
        cancel();
        return;
      }
      // A dialog can attach its ref again as focus moves into the portal.
      if (canvas.parentElement === dialog) return;
      positionFrame(canvas, box, dialog);
      canvas.style.opacity = '0';
      const fade = animateAction(canvas, 'attachment-step', [{ opacity }, { opacity: 0 }], 120);
      if (!fade) {
        cancel();
        return;
      }
      effect.current = fade;
      fade.addEventListener('finish', () => {
        canvas.remove();
        if (previous.current?.canvas === canvas) previous.current = undefined;
      }, { once: true });
      return;
    }
    if (entered.current) return;
    entered.current = true;
    const source = sourceOf(first, src);
    if (!source) return;
    cancelOverlay(source);
    const from = visibleBox(source);
    const box = visibleBox(node);
    if (!from || !box) return;
    const video = source instanceof HTMLVideoElement;
    if (video && (source.readyState < 2 || !source.videoWidth)) return;
    effect.current = animateAction(node, video ? 'open-attachment-video' : 'open-image', [
      { ...mediaTransform(box, from, true), opacity: .5 }, { translate: '0 0', scale: '1', opacity: 1 },
    ], 220);
    return effect.current;
  }, [first, src, cancel]);

  const videoRef = useCallback((dialog: HTMLElement | null) => {
    open(dialog?.querySelector('video') ?? null);
  }, [open]);

  function close() {
    const node = current.current;
    const source = sourceOf(first, src);
    const box = visibleBox(node);
    const target = source && visibleBox(source);
    if (node && source && box && target) {
      const snapshot = captureMedia(node, box);
      const video = node instanceof HTMLVideoElement;
      if (snapshot) playExit(source, snapshot, box, video ? 'close-attachment-video' : 'close-image', [
        { opacity: getComputedStyle(node).opacity, scale: '1', translate: '0 0' },
        { ...mediaTransform(box, target, true), opacity: .5 },
      ], video ? 220 : 170);
    }
    cancel();
  }

  return { open, videoRef, step, close };
}
