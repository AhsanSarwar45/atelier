/**
 * Marks drawn on an image, and the image with its marks drawn in.
 *
 * A mark is held in the image's own pixels, so it stays where it was drawn
 * however far the image is zoomed, and is as sharp in the saved file as the
 * image is.
 */
import { encoded, imageFileName } from '@/workbench/image-file';
import type { Point, Size } from '@/workbench/zoom-pan';

export type Shape = 'arrow' | 'line' | 'rectangle' | 'ellipse';
export type Tool = 'pen' | 'eraser' | Shape;

export interface Mark {
  tool: Tool;
  /** Any CSS colour. The eraser has no use for it. */
  color: string;
  /** How thick the line is, in the image's pixels. */
  width: number;
  /** Every point of a stroke, or the two ends of a shape. */
  points: Point[];
}

/** The longest side of a marked image. A phone's browser refuses a much larger canvas. */
const LONGEST_SIDE = 4096;

/** What a photo is encoded at when it is saved again. */
const PHOTO_QUALITY = 0.92;

/** The kinds a canvas can write. An image of any other kind is saved as PNG. */
const WRITABLE = ['image/jpeg', 'image/webp'];

/** Half the angle of an arrow's head. */
const HEAD_ANGLE = Math.PI / 7;

export const isStroke = (tool: Tool): tool is 'pen' | 'eraser' => tool === 'pen' || tool === 'eraser';

/** Whether there is anything to see: a shape needs a size, and a stroke can be a dot. */
export function isDrawn({ tool, points }: Mark): boolean {
  const [from, to] = [points[0], points[points.length - 1]];
  return Boolean(from && to) && (isStroke(tool) || Math.hypot(to!.x - from!.x, to!.y - from!.y) >= 1);
}

/** Through the middle of every two points, which rounds the corners off a hand's line. */
function stroke(path: CanvasRenderingContext2D, points: Point[]) {
  path.moveTo(points[0]!.x, points[0]!.y);
  for (let i = 1; i < points.length - 1; i += 1) {
    const [here, next] = [points[i]!, points[i + 1]!];
    path.quadraticCurveTo(here.x, here.y, (here.x + next.x) / 2, (here.y + next.y) / 2);
  }
  const last = points[points.length - 1]!;
  path.lineTo(last.x, last.y);
}

function shape(path: CanvasRenderingContext2D, tool: Shape, from: Point, to: Point, width: number) {
  const across = to.x - from.x;
  const down = to.y - from.y;
  if (tool === 'rectangle') return path.rect(from.x, from.y, across, down);
  if (tool === 'ellipse') {
    return path.ellipse(from.x + across / 2, from.y + down / 2, Math.abs(across / 2), Math.abs(down / 2), 0, 0, 2 * Math.PI);
  }
  path.moveTo(from.x, from.y);
  path.lineTo(to.x, to.y);
  if (tool === 'line') return;
  const head = Math.min(Math.hypot(across, down) * 0.7, width * 4.5);
  const back = Math.atan2(down, across) + Math.PI;
  path.moveTo(to.x + head * Math.cos(back - HEAD_ANGLE), to.y + head * Math.sin(back - HEAD_ANGLE));
  path.lineTo(to.x, to.y);
  path.lineTo(to.x + head * Math.cos(back + HEAD_ANGLE), to.y + head * Math.sin(back + HEAD_ANGLE));
}

/** Draws one mark. The eraser takes away the marks under it, so they need a canvas without the image. */
export function drawMark(canvas: CanvasRenderingContext2D, mark: Mark): void {
  if (!isDrawn(mark)) return;
  canvas.save();
  canvas.globalCompositeOperation = mark.tool === 'eraser' ? 'destination-out' : 'source-over';
  canvas.strokeStyle = mark.tool === 'eraser' ? '#000' : mark.color;
  canvas.lineWidth = mark.width;
  canvas.lineCap = 'round';
  canvas.lineJoin = 'round';
  canvas.beginPath();
  if (isStroke(mark.tool)) stroke(canvas, mark.points);
  else shape(canvas, mark.tool, mark.points[0]!, mark.points[mark.points.length - 1]!, mark.width);
  canvas.stroke();
  canvas.restore();
}

/** An empty canvas of an image's shape, whose drawing is in the image's own pixels. */
export function canvasFor(image: Size, longest: number): { canvas: HTMLCanvasElement; draw: CanvasRenderingContext2D } {
  const canvas = document.createElement('canvas');
  return { canvas, draw: fitCanvas(canvas, image, longest) };
}

/** Gives a canvas the image's shape, no longer than `longest`, and empties it. */
export function fitCanvas(canvas: HTMLCanvasElement, image: Size, longest: number): CanvasRenderingContext2D {
  const scale = Math.min(1, longest / Math.max(image.width, image.height));
  canvas.width = Math.max(1, Math.round(image.width * scale));
  canvas.height = Math.max(1, Math.round(image.height * scale));
  const draw = canvas.getContext('2d');
  if (!draw) throw new Error('The browser is out of memory for images');
  draw.setTransform(canvas.width / image.width, 0, 0, canvas.height / image.height, 0, 0);
  return draw;
}

/** The image with its marks drawn in, as a file of the same name and, where a canvas can write it, the same kind. */
export async function markedFile(image: HTMLImageElement, marks: readonly Mark[], name: string, type: string): Promise<File> {
  const size = { width: image.naturalWidth, height: image.naturalHeight };
  const whole = canvasFor(size, LONGEST_SIDE);
  const layer = canvasFor(size, LONGEST_SIDE);
  marks.forEach((mark) => drawMark(layer.draw, mark));
  whole.draw.drawImage(image, 0, 0, size.width, size.height);
  whole.draw.drawImage(layer.canvas, 0, 0, size.width, size.height);
  const bytes = await encoded(whole.canvas, WRITABLE.includes(type) ? type : 'image/png', PHOTO_QUALITY);
  return new File([bytes], imageFileName(name, bytes.type), { type: bytes.type });
}
