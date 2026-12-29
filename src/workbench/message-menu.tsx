'use client';

/**
 * The menu behind a right-click on a message in a chat, or behind the message's
 * Message actions button on a phone (bw-yszdw).
 *
 * A phone's long press selects text, and the browser draws the handles that
 * extend the selection. A menu opened by the same press covered the handles and
 * kept the one word selected at that moment, so a phone gets a button instead.
 *
 * A right-click's menu hangs off the point that was pressed, the way the path chips' menu does
 * (`path-menu.tsx`), and stays out of the way of what already has a menu of its
 * own: a file chip keeps the chip's menu, a link keeps the browser's, which
 * is where "Open in new tab" lives, and so does an image, which is where
 * "Copy image" and "Save image as" live.
 *
 * What it offers is decided when it opens rather than when it is drawn: text
 * the user had selected inside this message is read at the press, because
 * the menu taking focus is free to clear the selection before an item is
 * chosen.
 *
 * "Copy message" and "Copy selection" copy the way Ctrl+C does: the words as
 * read for a plain paste, and the words drawn as HTML for a rich one, so a
 * link pastes as a link. On a phone the plain text has each link's address too,
 * for an app that pastes only that. "Copy as Markdown" and "Copy selection as Markdown"
 * copy the words as written (`markdown-html.ts`).
 *
 * Copying works anywhere a message is drawn. Everything that reaches the chat
 * itself — sending again, the message input, a link to the message — comes from
 * `MessageReplies`, which only the chat's own conversation provides, so a
 * message drawn anywhere else offers copying alone (bw-drvtr.2).
 */

import {
  createContext,
  useCallback,
  useContext,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type RefObject,
} from 'react';

import { Copy, FileCode, Link, MoreHorizontal, Pencil, Quote, RotateCcw, TextSelect } from 'lucide-react';

import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { PointerAnchor } from '@/components/ui/point-anchor';
import { isTouchScreen, useTouchScreen } from '@/hooks/use-touch-screen';
import { copyAndSay, copyRichAndSay } from '@/lib/clipboard';
import { selectedContents, selectionWithAddresses } from '@/lib/copied-selection';
import { htmlToMarkdown, markdownToHtml, markdownToPlain } from '@/lib/markdown-html';
import { cn } from '@/lib/utils';
import { imageMarker, imageId, type DraftImage } from '@/workbench/composer-attachments';
import type { TranscriptItem } from '@/workbench/fold';
import { fullTimestamp, ItemTime, timestampOf } from '@/workbench/item-time';
import { chipUnder } from '@/workbench/path-chip';

type Message = Extract<TranscriptItem, { kind: 'message' }>;

/** What the open chat lets a message do to it. */
export interface MessageReplies {
  /** Send these words and images again, as a new message. */
  resend: (draft: string, images: DraftImage[]) => void;
  /** Put them in the message input, after anything already written there. */
  edit: (draft: string, images: DraftImage[]) => void;
  /** Put this text in the message input as a quote. */
  quote: (text: string) => void;
  /** The address that opens this chat at the message. */
  linkTo: (messageId: string) => string;
}

export const MessageRepliesContext = createContext<MessageReplies | null>(null);

/**
 * A sent message as the message input holds one: its words, with a marker
 * wherever an image sat, and the images under fresh ids. Sending that again
 * goes through the same steps as typing it, images in their places.
 *
 * Every image gets a badge. One with no place in the words (written before
 * images had one) is drawn above them, so its badge goes at the start. An
 * image with no badge would still be sent, yet the message input would not
 * show it.
 */
export function messageAsDraft(item: Pick<Message, 'text' | 'images'>): { draft: string; images: DraftImage[] } {
  const images = item.images.map((image) => ({ ...image, id: imageId() }));
  const placed = images
    .map((image) => ({ image, at: Math.max(0, Math.min(item.text.length, image.at ?? 0)) }))
    .sort((a, b) => a.at - b.at);
  let draft = '';
  let from = 0;
  for (const { image, at } of placed) {
    draft += item.text.slice(from, at) + imageMarker(image.id);
    from = at;
  }
  return { draft: draft + item.text.slice(from), images };
}

/** The text as a quote: every line marked, then a line to answer on. */
export function quoted(text: string): string {
  return `${text.trim().split('\n').map((line) => (line ? `> ${line}` : '>')).join('\n')}\n\n`;
}

/** Where the menu was asked for, and the selection it was asked over. */
interface Asked {
  x: number;
  y: number;
  selected: Selected;
}

/** Text selected in a message, in each form a copy of it can take. */
interface Selected {
  /** The words as read; empty when nothing is selected. */
  text: string;
  /** The selection as drawn, for a rich paste. */
  html: string;
  /** The selection written back as markdown. */
  markdown: string;
}

const NOTHING_SELECTED: Selected = { text: '', html: '', markdown: '' };

/**
 * The part of `range` inside `box`, when that is everything it selects. A
 * selection dragged to the end of a message often ends at the start of whatever
 * follows, with nothing there selected.
 */
function rangeWithin(box: HTMLElement, range: Range): Range | null {
  if (box.contains(range.commonAncestorContainer)) return range;
  if (!range.intersectsNode(box)) return null;
  const inside = range.cloneRange();
  if (!box.contains(range.startContainer)) inside.setStart(box, 0);
  if (!box.contains(range.endContainer)) inside.setEnd(box, box.childNodes.length);
  return inside.toString().trim() === range.toString().trim() ? inside : null;
}

/** Text selected inside `box` right now, or nothing. */
function selectedIn(box: HTMLElement): Selected {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return NOTHING_SELECTED;
  const range = rangeWithin(box, selection.getRangeAt(0));
  if (!range) return NOTHING_SELECTED;
  const contents = selectedContents([range]);
  const written = isTouchScreen() ? selectionWithAddresses([range]) : null;
  return {
    text: written?.text ?? selection.toString(),
    html: written?.html ?? contents.innerHTML,
    markdown: htmlToMarkdown(contents),
  };
}

/** A press that something inside the message answers for itself. */
function hasItsOwnMenu(target: EventTarget | null): boolean {
  if (chipUnder(target)) return true;
  return Boolean((target as HTMLElement | null)?.closest?.('a[href], img'));
}

/** What a message puts on itself, and what it draws beside itself. */
export interface MessageActions {
  /** Spread onto the message's own box. */
  box: {
    ref: RefObject<HTMLDivElement>;
    onContextMenu: (event: ReactMouseEvent<HTMLElement>) => void;
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => void;
  };
  /** The right-click menu, and on a touch screen the button that opens the same one. */
  menu: ReactNode;
}

/** The menu for one message. */
export function useMessageActions(item: Message, footerClassName?: string): MessageActions {
  const ref = useRef<HTMLDivElement>(null);
  const [asked, setAsked] = useState<Asked | null>(null);
  /** What the last press was made with; not every browser says on `contextmenu`. */
  const pressedWith = useRef('');
  const touch = useTouchScreen();
  const at = timestampOf(item);

  const onPointerDown = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    pressedWith.current = event.pointerType;
  }, []);

  const onContextMenu = useCallback((event: ReactMouseEvent<HTMLElement>) => {
    if (hasItsOwnMenu(event.target)) return;
    // A long press on a phone. Preventing it would cancel the text selection.
    if (isTouchScreen() && pressedWith.current !== 'mouse') return;
    event.preventDefault();
    setAsked({ x: event.clientX, y: event.clientY, selected: selectedIn(event.currentTarget) });
  }, []);

  const showFooter = touch || at !== null;

  return {
    box: { ref, onContextMenu, onPointerDown },
    menu: (
      <>
        {asked && (
          <DropdownMenu open modal={false} onOpenChange={(now) => { if (!now) setAsked(null); }}>
            <PointerAnchor at={{ left: asked.x, top: asked.y }} />
            <DropdownMenuContent align="start" side="bottom" sideOffset={0} className="w-64" data-testid="message-menu">
              <MessageMenuItems item={item} selected={asked.selected} />
            </DropdownMenuContent>
          </DropdownMenu>
        )}
        {showFooter && (
          <div
            data-testid="message-footer"
            className={cn(
              'mt-1 flex select-none items-center gap-1.5',
              item.role === 'user'
                ? 'justify-end'
                : touch && at !== null
                  ? 'justify-between'
                  : touch
                    ? 'justify-end'
                    : 'justify-start',
              footerClassName,
            )}
          >
            <ItemTime at={at} />
            {touch && <MessageActionsButton item={item} message={ref} />}
          </div>
        )}
      </>
    ),
  };
}

/** The button under a message on a touch screen, and its menu. */
function MessageActionsButton({ item, message }: { item: Message; message: RefObject<HTMLDivElement> }) {
  const [open, setOpen] = useState(false);
  /** Kept while the menu closes, so its items stay put as it fades. */
  const [selected, setSelected] = useState(NOTHING_SELECTED);
  /** Read as the finger lands: the tap that follows may clear the selection. */
  const pressed = useRef<Selected | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const read = () => (message.current ? selectedIn(message.current) : NOTHING_SELECTED);
  const show = () => {
    setSelected(pressed.current ?? read());
    pressed.current = null;
    setOpen(true);
  };
  return (
    <DropdownMenu open={open} onOpenChange={(now) => (now ? show() : setOpen(false))}>
      <DropdownMenuTrigger asChild>
        <Button
          ref={button}
          variant="dim"
          size="xs"
          mode="icon"
          className="w-7 px-0"
          data-reach="band"
          aria-label="Message actions"
          data-testid="message-actions"
          // The menu's own trigger opens as a finger lands, which is also how
          // a scroll starts. A click is a finished tap.
          onPointerDown={(event) => {
            event.preventDefault();
            pressed.current = read();
          }}
          onPointerCancel={() => { pressed.current = null; }}
          onClick={show}
        >
          <MoreHorizontal aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        className="w-64"
        data-testid="message-menu"
        // A menu still fading out counts this tap as one outside it, and
        // would close the menu the tap has just opened again.
        onPointerDownOutside={(event) => {
          if (button.current?.contains(event.detail.originalEvent.target as Node)) event.preventDefault();
        }}
      >
        <MessageMenuItems item={item} selected={selected} />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** What can be done with a message, and with the text selected in it. */
function MessageMenuItems({ item, selected }: { item: Message; selected: Selected }) {
  const replies = useContext(MessageRepliesContext);
  const at = timestampOf(item);
  return (
    <>
      {selected.text && (
        <>
          <DropdownMenuItem
            data-testid="message-menu-copy-selection"
            onSelect={() => copyRichAndSay(selected.text, selected.html, 'Selection copied')}
          >
            <TextSelect />
            Copy selection
          </DropdownMenuItem>
          <DropdownMenuItem
            data-testid="message-menu-copy-selection-markdown"
            onSelect={() => copyAndSay(selected.markdown, 'Selection copied as Markdown')}
          >
            <FileCode />
            Copy selection as Markdown
          </DropdownMenuItem>
        </>
      )}
      <DropdownMenuItem
        data-testid="message-menu-copy"
        onSelect={() => copyRichAndSay(markdownToPlain(item.text, { addresses: isTouchScreen() }), markdownToHtml(item.text), 'Message copied')}
      >
        <Copy />
        Copy message
      </DropdownMenuItem>
      <DropdownMenuItem data-testid="message-menu-copy-markdown" onSelect={() => copyAndSay(item.text, 'Copied as Markdown')}>
        <FileCode />
        Copy as Markdown
      </DropdownMenuItem>
      {replies && (
        <>
          <DropdownMenuItem
            data-testid="message-menu-copy-link"
            onSelect={() => copyAndSay(new URL(replies.linkTo(item.id), window.location.origin).toString(), 'Link copied')}
          >
            <Link />
            Copy link to message
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          {/* What was selected, when something was; otherwise all of it. */}
          <DropdownMenuItem data-testid="message-menu-quote" onSelect={() => replies.quote(selected.markdown || item.text)}>
            <Quote />
            Quote in reply
          </DropdownMenuItem>
          {/* Only what the user wrote to this chat: a subagent's prompt was
              written by the main agent, not the user. */}
          {item.role === 'user' && !item.parentId && (
            <>
              <DropdownMenuItem data-testid="message-menu-edit" onSelect={() => {
                const { draft, images } = messageAsDraft(item);
                replies.edit(draft, images);
              }}>
                <Pencil />
                Edit and resend
              </DropdownMenuItem>
              <DropdownMenuItem data-testid="message-menu-resend" onSelect={() => {
                const { draft, images } = messageAsDraft(item);
                replies.resend(draft, images);
              }}>
                <RotateCcw />
                Resend
              </DropdownMenuItem>
            </>
          )}
        </>
      )}
      {at !== null && (
        <>
          <DropdownMenuSeparator />
          <DropdownMenuLabel
            data-testid="message-menu-time"
            className="text-xs font-normal tabular-nums text-muted-foreground"
          >
            {fullTimestamp(at)}
          </DropdownMenuLabel>
        </>
      )}
    </>
  );
}
