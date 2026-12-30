/**
 * An image the page shows, as a file: to attach to a message, to save, or to
 * draw on.
 */
import { request } from '@/lib/api';

/** An image as it stands on the page: where its bytes are, and its description. */
export interface ShownImage {
  src: string;
  alt: string;
}

/** How long an image may take to arrive. A photo over a slow link needs more than a read does. */
const DEADLINE_MS = 60_000;

/** The longest file name made from a description, without its ending. */
const LONGEST_NAME = 60;

const ENDINGS: Record<string, string> = { 'image/jpeg': 'jpg', 'image/svg+xml': 'svg' };

/** The ending of a file of this type: `jpg` for `image/jpeg`. */
const endingOf = (type: string) => ENDINGS[type] ?? type.replace(/^image\//, '').replace(/[^a-z0-9].*$/, '');

/**
 * What to call an image of this type. `said` is its file name, whose ending is
 * put right, or a description of it, which is made into a name.
 */
export function imageFileName(said: string, type: string): string {
  const last = said.slice(Math.max(said.lastIndexOf('/'), said.lastIndexOf('\\')) + 1).trim();
  const [, stem, ending] = /^(.+)\.([a-z0-9]{2,4})$/i.exec(last) ?? [];
  const right = endingOf(type);
  if (stem) {
    const same = ending!.toLowerCase().replace('jpeg', 'jpg') === right;
    return same ? last : `${stem}.${right}`;
  }
  const words = said.replace(/[^\p{L}\p{N}]+/gu, '-').slice(0, LONGEST_NAME).replace(/^-+|-+$/g, '');
  return `${words || 'image'}.${right}`;
}

/** The image's own bytes, as a file. */
export async function imageFile({ src, alt }: ShownImage): Promise<File> {
  const response = await request(src, { deadlineMs: DEADLINE_MS });
  if (!response.ok) throw new Error((await response.text()) || `The server answered ${response.status}`);
  const bytes = await response.blob();
  if (!bytes.type.startsWith('image/')) throw new Error('The file is not an image');
  return new File([bytes], imageFileName(alt, bytes.type), { type: bytes.type });
}

/** What a canvas holds, encoded as `type`, or as PNG by a browser that cannot. */
export function encoded(canvas: HTMLCanvasElement, type: string, quality?: number): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('The image is too large to save'))), type, quality);
  });
}

/** The image as PNG, the one kind every clipboard takes. */
export async function asPng(image: Blob): Promise<Blob> {
  if (image.type === 'image/png') return image;
  const url = URL.createObjectURL(image);
  try {
    const drawn = new Image();
    drawn.src = url;
    await drawn.decode();
    const canvas = document.createElement('canvas');
    canvas.width = drawn.naturalWidth;
    canvas.height = drawn.naturalHeight;
    canvas.getContext('2d')?.drawImage(drawn, 0, 0);
    return await encoded(canvas, 'image/png');
  } finally {
    URL.revokeObjectURL(url);
  }
}
