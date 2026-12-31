/**
 * The attachments of one message, laid out the way a chat app lays out images.
 *
 * Stacked one under another at full bubble width, two screenshots pushed the
 * words of the message off the screen and a message of five was a page of its
 * own — which is what the manager was looking at (bw-uu9x.10). Every messaging
 * app answers this the same way: the files of one message are a block, the
 * block has a maximum width, and the number of columns depends on the number
 * of attachments.
 *
 * It rendered images only, so a message with a video, a recording or a zip
 * showed the user no attachments, although the message input had shown all
 * three as tiles a moment earlier (bw-oamr.9). Every file is rendered now, by
 * the same `AttachmentFace` the message input's tray uses, so a zip looks the
 * same in both places.
 *
 * The block is a thumbnail and nothing more. Clicking anything in it opens that
 * file whole, which is what makes cropping a cell safe — and it is also where
 * the wheel zoom and the drag live (bw-gy6z). A cell here is too small to look
 * around inside and would have to fight the transcript for the wheel, so the
 * gesture belongs to the viewer that opens, not to the thumbnail.
 */
import { fileKind } from '@/components/file-kinds';
import { Button } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { lookOf, opens } from '@/workbench/attachment-look';
import { useThumbnailSource } from '@/workbench/attachment-motion';
import { attachmentSrc } from '@/workbench/attachment-store';
import { AttachmentFace } from '@/workbench/attachment-tile';
import { inlineMediaBounds } from '@/workbench/media-bounds';
import type { ImagePayload, OnLook } from '@/workbench/protocol';
import { StoredImage } from '@/workbench/stored-image';

/**
 * How many files stand side by side, given how many the message holds.
 *
 * One keeps the row to itself. Two, and three, stand across. Four goes two and
 * two rather than three and a lonely one — a square reads as a set, a trailing
 * single reads as a mistake. Past four it is threes, so five is three then two
 * and six is three then three, and a message of a dozen is four tidy rows
 * rather than a column a scroll long.
 */
export function acrossFor(count: number): number {
  if (count <= 3) return count;
  if (count === 4) return 2;
  return 3;
}

/**
 * What a message from the agent shows above its words.
 *
 * Their own message shows everything it carries, because they put it there and the
 * strip is the one they wrote it with. The agent's shows only what there is
 * something to look at: an image, a video, a recording. A row of icons for
 * every file an agent mentioned would be a second, worse copy of what it
 * already said in words — the manager asked for exactly this split.
 */
export function shownFrom(role: 'user' | 'assistant', files: ImagePayload[]): ImagePayload[] {
  if (role === 'user') return files;
  return files.filter((file) => ['image', 'video', 'audio'].includes(lookOf(file)));
}

/**
 * How wide the whole block may get, whatever the bubble around it allows.
 *
 * A message is words with files in it, not a gallery: past this the image is
 * the message. Three across inside it still leaves each thumbnail wide enough
 * to recognise a screenshot by.
 */
const BLOCK = 'w-full max-w-[24rem]';

/** What every cell wears, however many of them there are. */
const THUMB =
  'block overflow-hidden rounded border border-border/60 transition-opacity hover:opacity-90';

export interface AttachmentGridProps {
  files: ImagePayload[];
  /** Open one whole, over the chat, with the rest of the block to step through. */
  onLook: OnLook;
}

export function AttachmentGrid({ files, onLook }: AttachmentGridProps): JSX.Element | null {
  const rememberThumbnail = useThumbnailSource();
  if (files.length === 0) return null;
  const across = acrossFor(files.length);
  const alone = files.length === 1;
  // What the viewer steps through once one is open: the block's files that
  // open at all, in the order they are drawn. A zip that opens nothing would
  // be a step that shows nothing.
  const set = files.filter(opens);

  return (
    <div
      data-testid="attachment-grid"
      data-attachment-group=""
      data-across={across}
      className={`mb-2 grid gap-1 ${BLOCK}`}
      // The column count is a number, not one of a handful of names, so it is
      // set here rather than as a class: Tailwind only ships the classes it can
      // read in the source, and `grid-cols-${across}` is not among them.
      style={{ gridTemplateColumns: `repeat(${across}, minmax(0, 1fr))` }}
    >
      {files.map((file, i) => {
        const look = lookOf(file);
        const openable = opens(file);
        const press = openable ? () => onLook(file, set) : undefined;

        // An image keeps the drawing it has always had, and the reason is a
        // layout one rather than a drawing one: an image ALONE has a shape of
        // its own worth keeping, and a screenshot cropped for nothing is a
        // screenshot half lost. Nothing else in here has a shape — a zip is an
        // icon and a name at whatever size the cell is — so everything else
        // takes the common cell and `AttachmentFace` fills it.
        if (look === 'image') {
          return (
            // The image is inside a button rather than clicked itself, so a
            // keyboard can reach it and a screen reader hears it as something to
            // press; the image keeps its own name, which is the button's too.
            <Tooltip key={i} label="Open full size">
              <Button
                type="button"
                variant="foreground"
                size="none"
                data-testid="message-image-open"
                onClickCapture={rememberThumbnail}
                onClick={press}
                className={cn('block cursor-zoom-in p-0', alone ? 'justify-self-start' : 'w-full')}
              >
                <StoredImage
                  data-testid="message-image"
                  src={attachmentSrc(file)}
                  alt={file.alt}
                  className={cn(THUMB, alone ? 'object-contain' : 'aspect-[4/3] w-full object-cover')}
                  style={alone ? inlineMediaBounds(file) : undefined}
                />
              </Button>
            </Tooltip>
          );
        }

        return (
          <Tooltip key={i} label={openable ? `${file.alt} — click to open it full size` : file.alt}>
            <Button
              type="button"
              variant="foreground"
              size="none"
              data-testid="message-attachment"
              onClickCapture={rememberThumbnail}
              data-file-kind={fileKind(file.alt)}
              data-look={look}
              aria-label={file.alt}
              onClick={press}
              disabled={!openable}
              className={cn(
                THUMB,
                'relative block aspect-[4/3] w-full p-0 text-left',
                openable ? 'cursor-zoom-in' : 'cursor-default',
              )}
            >
              <AttachmentFace file={file} />
            </Button>
          </Tooltip>
        );
      })}
    </div>
  );
}
