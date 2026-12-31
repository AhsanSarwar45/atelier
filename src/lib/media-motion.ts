import { motionAllowed } from '@/lib/interaction-motion';

export type Media = HTMLImageElement | HTMLVideoElement;

/** Capture decoded pixels only. Keep the backing store bounded even at maximum zoom. */
export function captureMedia(media: Media | null, box: DOMRect) {
  if (!media || !motionAllowed()) return;
  const video = media instanceof HTMLVideoElement;
  if (video ? media.readyState < 2 : !media.complete) return;
  const width = video ? media.videoWidth : media.naturalWidth;
  const height = video ? media.videoHeight : media.naturalHeight;
  if (!width || !height || !box.width || !box.height) return;
  const scale = Math.min(1, Math.min(box.width, innerWidth) / width, Math.min(box.height, innerHeight) / height);
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(width * scale));
  canvas.height = Math.max(1, Math.round(height * scale));
  canvas.setAttribute('aria-hidden', 'true');
  canvas.inert = true;
  canvas.style.pointerEvents = 'none';
  canvas.style.objectFit = 'contain';
  const context = canvas.getContext('2d');
  if (!context) return;
  try {
    context.drawImage(media, 0, 0, canvas.width, canvas.height);
    return canvas;
  } catch {
    // The decoder may have released the frame as the video changed.
    return;
  }
}

export function visibleBox(node: Element | null) {
  if (!node?.isConnected || !motionAllowed()) return;
  const box = node.getBoundingClientRect();
  if (box.width && box.height && box.bottom > 0 && box.top < innerHeight && box.right > 0 && box.left < innerWidth) return box;
}

/** A transform from the final layout to the previous on-screen rectangle. */
export function mediaTransform(box: DOMRect, from: DOMRect, uniform = false): Keyframe {
  const x = from.left - box.left + (from.width - box.width) / 2;
  const y = from.top - box.top + (from.height - box.height) / 2;
  const w = from.width / box.width;
  const h = from.height / box.height;
  return { translate: `${x}px ${y}px`, scale: uniform ? String(Math.min(w, h)) : `${w} ${h}` };
}

export function positionFrame(canvas: HTMLCanvasElement, box: DOMRect, container: Element = document.body) {
  Object.assign(canvas.style, {
    position: 'fixed', zIndex: container === document.body ? '49' : '1', margin: '0', left: box.left + 'px', top: box.top + 'px',
    width: box.width + 'px', height: box.height + 'px',
  });
  container.appendChild(canvas);
}
