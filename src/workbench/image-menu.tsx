'use client';

/**
 * The menu behind a right-click on an image of a chat, or behind a long press
 * on one: put the image in the message input, copy it, save it.
 *
 * The whole transcript has one set of handlers, as it has for its file chips
 * (`path-menu.tsx`). An image can be an attachment, one the agent showed, half
 * of a comparison or part of some markdown, and all of them get the same menu.
 *
 * The browser's own menu has more, such as opening the image in a new tab, and
 * holding Shift still brings that one up. An image with nowhere to go, on a
 * task card or in a chat that another program holds, keeps the browser's menu.
 */

import {
  createContext,
  useCallback,
  useContext,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type SyntheticEvent,
} from 'react';

import { Copy, Download, ImagePlus } from 'lucide-react';

import { DropdownMenu, DropdownMenuContent, DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { PointerAnchor } from '@/components/ui/point-anchor';
import { useLongPress } from '@/hooks/use-long-press';
import { toast } from '@/hooks/use-toast';
import { COPY_REFUSED } from '@/lib/clipboard';
import { cn } from '@/lib/utils';
import { insideAndroidApp, tellAndroidApp } from '@/workbench/android-app';
import { saveBlob } from '@/workbench/download-file';
import { asPng, imageFile, type ShownImage } from '@/workbench/image-file';
import { chipUnder } from '@/workbench/path-chip';

/** Puts an image in the message input, where there is one to put it in. */
export const AddImageContext = createContext<((file: File) => void) | null>(null);

/** An image drawn smaller than this, in pixels, is an icon. */
const SMALLEST = 32;

const couldNot = (what: string, error: unknown) => toast({
  title: `Couldn't ${what} the image`,
  description: error instanceof Error ? error.message : undefined,
  variant: 'destructive',
});

/**
 * Adds an image to the message. `whenAdded` runs once its bytes are here, and
 * before the message input takes them, so that a viewer over it can close.
 */
export function useAddToMessage(whenAdded?: () => void): { add: ((image: ShownImage) => void) | null; adding: boolean } {
  const give = useContext(AddImageContext);
  const [adding, setAdding] = useState(false);
  const add = useCallback(async (image: ShownImage) => {
    setAdding(true);
    try {
      const file = await imageFile(image);
      whenAdded?.();
      give?.(file);
    } catch (error) {
      couldNot('add', error);
    } finally {
      setAdding(false);
    }
  }, [give, whenAdded]);
  return { add: give && ((image) => void add(image)), adding };
}

/** A browser copies an image only on a secure page, and the phone's app cannot. */
const copies = () => window.isSecureContext && typeof ClipboardItem !== 'undefined' && !insideAndroidApp();

async function copyImage(image: ShownImage): Promise<void> {
  try {
    // The clipboard is asked at once and given the bytes later: Safari takes
    // a copy only while the click still counts.
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': imageFile(image).then(asPng) })]);
    toast({ title: 'Image copied' });
  } catch {
    toast(COPY_REFUSED);
  }
}

/** The server's own path to an image, or null for one that is not the server's. */
function pathOf(src: string): string | null {
  const url = new URL(src, window.location.href);
  return url.origin === window.location.origin ? url.pathname + url.search : null;
}

/** The app downloads from the server, and cannot take bytes that only the page has. */
const saves = (image: ShownImage) => !insideAndroidApp() || pathOf(image.src) !== null;

async function saveImage(image: ShownImage): Promise<void> {
  try {
    const file = await imageFile(image);
    const url = pathOf(image.src);
    if (url === null || !tellAndroidApp({ type: 'download', url, name: file.name })) saveBlob(file, file.name);
  } catch (error) {
    couldNot('save', error);
  }
}

/**
 * The image that was pressed. Pressing the badge over an image, or the key for
 * a menu while an image has the focus, reaches the button around it.
 */
export function imageUnder(target: EventTarget | null): HTMLImageElement | null {
  if (!(target instanceof Element) || chipUnder(target)) return null;
  const image = target.closest('img') ?? target.closest('button')?.querySelector('img') ?? null;
  const drawn = image?.getBoundingClientRect();
  return drawn && drawn.width > 0 && Math.min(drawn.width, drawn.height) < SMALLEST ? null : image;
}

/** React hands on what happens in a window opened from here, too. */
const imageIn = ({ target, currentTarget }: SyntheticEvent) => (currentTarget.contains(target as Node) ? imageUnder(target) : null);

/** Gives every image inside it the menu. `onAdd` runs when one is added to the message. */
export function ImageMenuArea({ children, onAdd }: { children: ReactNode; onAdd?: () => void }) {
  const { add } = useAddToMessage(onAdd);
  const [asked, setAsked] = useState<{ at: { left: number; top: number }; image: ShownImage } | null>(null);

  const ask = ({ x, y }: { x: number; y: number }, image: HTMLImageElement) => {
    setAsked({ at: { left: x, top: y }, image: { src: image.currentSrc || image.src, alt: image.alt } });
  };
  const { press, letGo, handlers } = useLongPress<HTMLImageElement>(ask);

  const area = add && {
    onContextMenu: (event: ReactMouseEvent) => {
      if (event.defaultPrevented || event.shiftKey) return;
      const image = imageIn(event);
      if (!image) return;
      event.preventDefault();
      event.stopPropagation();
      letGo();
      ask({ x: event.clientX, y: event.clientY }, image);
    },
    onPointerDown: (event: ReactPointerEvent) => press(event, imageIn(event)),
    ...handlers,
  };

  return (
    <>
      {/* An iPhone keeps its own menu where there is no other. */}
      <div className={cn('contents', area && '[&_img]:[-webkit-touch-callout:none]')} {...area}>{children}</div>
      {add && asked && (
        <DropdownMenu open modal={false} onOpenChange={(now) => { if (!now) setAsked(null); }}>
          <PointerAnchor at={asked.at} />
          <DropdownMenuContent align="start" side="bottom" sideOffset={0} className="w-48" data-testid="image-menu">
            <DropdownMenuItem data-testid="image-menu-add" onSelect={() => add(asked.image)}>
              <ImagePlus /> Add to message
            </DropdownMenuItem>
            {copies() && (
              <DropdownMenuItem data-testid="image-menu-copy" onSelect={() => void copyImage(asked.image)}>
                <Copy /> Copy image
              </DropdownMenuItem>
            )}
            {saves(asked.image) && (
              <DropdownMenuItem data-testid="image-menu-save" onSelect={() => void saveImage(asked.image)}>
                <Download /> Save image
              </DropdownMenuItem>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      )}
    </>
  );
}
