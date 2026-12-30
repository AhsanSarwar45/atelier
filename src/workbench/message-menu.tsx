'use client';

/**
 * The menu behind a right-click on an item of a chat, or behind the item's
 * actions button on a phone (bw-yszdw). A message can be copied, quoted and
 * sent again; every item, of whatever kind, has a link (`ItemActions`).
 *
 * A phone's long press selects text, and the browser draws the handles that
 * extend the selection. A menu opened by the same press covered the handles and
 * kept the one word selected at that moment, so a phone gets a button instead.
 *
 * A right-click's menu hangs off the point that was pressed, the way the path chips' menu does
 * (`path-menu.tsx`), and stays out of the way of what already has a menu of its
 * own: a file chip keeps the chip's menu, an image keeps the image's
 * (`image-menu.tsx`), and a link keeps the browser's, which is where
 * "Open in new tab" lives.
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
 * In the Android app, Quote and Copy as Markdown are also in Android's own text
 * selection menu, where the text was selected (`android-selection.ts`).
 *
 * Copying works anywhere a message is drawn. Everything that reaches the chat
 * itself — sending again, the message input, a fork, a link to the message — comes from
 * `MessageReplies`, which only the chat's own conversation provides, so a
 * message drawn anywhere else offers copying alone (bw-drvtr.2).
 */

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ClipboardEvent as ReactClipboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type RefObject,
} from 'react';

import { ArrowLeftRight, Copy, FileCode, GitFork, Link, MoreHorizontal, Pencil, Quote, RotateCcw, TextSelect } from 'lucide-react';

import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from '@/components/ui/dropdown-menu';
import { PointerAnchor, type PointerAt } from '@/components/ui/point-anchor';
import { isTouchScreen, useTouchScreen } from '@/hooks/use-touch-screen';
import { copyAndSay, copyRichAndSay } from '@/lib/clipboard';
import { selectedContents, selectionWithAddresses } from '@/lib/copied-selection';
import { drawnToPlain, htmlToMarkdown, markdownToHtml, markdownToPlain } from '@/lib/markdown-html';
import { cn } from '@/lib/utils';
import { offerForSelection } from '@/workbench/android-selection';
import { imageMarker, imageId, type DraftImage } from '@/workbench/composer-attachments';
import type { TranscriptItem } from '@/workbench/fold';
import { imageUnder } from '@/workbench/image-menu';
import { linkIdOf } from '@/workbench/item-links';
import { fullTimestamp, ItemActionsButton, ItemTime, shortTimestamp, stampWidthPx, timestampOf } from '@/workbench/item-time';
import { chipUnder } from '@/workbench/path-chip';

export type Message = Extract<TranscriptItem, { kind: 'message' }>;

/** What the open chat lets a message do to it. */
export interface MessageReplies {
  /** Send these words and images again, as a new message. */
  resend: (draft: string, images: DraftImage[]) => void;
  /** Put them in the message input, after anything already written there. */
  edit: (draft: string, images: DraftImage[]) => void;
  /** Put this text in the message input as a quote. */
  quote: (text: string) => void;
  /** Fork the chat at this message; `choose` asks for the provider first. */
  fork: (item: Message, choose: boolean) => void;
  /** The address that opens this chat at an item, named as `linkIdOf` does. */
  linkTo: (linkId: string) => string;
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
  const includesStamp = Boolean(range.cloneContents().querySelector('[data-message-stamp]'));
  const written = isTouchScreen() ? selectionWithAddresses([range]) : null;
  const text = written?.text ?? (includesStamp ? drawnToPlain(contents) : selection.toString());
  if (!text.trim()) return NOTHING_SELECTED;
  return {
    text,
    html: written?.html ?? contents.innerHTML,
    markdown: htmlToMarkdown(contents),
  };
}

/** A press that something inside the item answers for itself. */
function hasItsOwnMenu(target: EventTarget | null): boolean {
  if (chipUnder(target) || imageUnder(target)) return true;
  return Boolean((target as HTMLElement | null)?.closest?.('a[href], img, input, textarea, [contenteditable="true"]'));
}

/** What an item puts on itself, inside its last box, and beside itself. */
export interface Actions {
  /** Spread onto the item's own box. */
  box: {
    ref: RefObject<HTMLDivElement>;
    onContextMenu: (event: ReactMouseEvent<HTMLElement>) => void;
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => void;
    onCopy: (event: ReactClipboardEvent<HTMLElement>) => void;
  };
  /** The corner timestamp (on touch screens, the actions button). */
  stamp: ReactNode;
  /** CSS width reserved on the last line of a message box for `stamp`. */
  stampWidth: string;
  /** The portalled menus, rendered outside `box` so menu events never bubble in. */
  menu: ReactNode;
}

/** The menu and in-bubble timestamp for one message. */
export function useMessageActions(item: Message): Actions {
  return useActions({
    at: timestampOf(item),
    name: 'Message actions',
    items: (selected) => <MessageMenuItems item={item} selected={selected} />,
  });
}

/** An item's menu, and the timestamp that opens it on a touch screen. */
function useActions({ at, name, items }: {
  at: number | null;
  /** What the button that opens the menu is called. */
  name: string;
  items: (selected: Selected) => ReactNode;
}): Actions {
  const ref = useRef<HTMLDivElement>(null);
  const [asked, setAsked] = useState<Asked | null>(null);
  /** What the last press was made with; not every browser says on `contextmenu`. */
  const pressedWith = useRef('');
  const touch = useTouchScreen();
  const label = at !== null ? shortTimestamp(at) : null;

  const [touchOpen, setTouchOpen] = useState(false);
  const [touchAt, setTouchAt] = useState<PointerAt | null>(null);
  /** Kept while the menu closes, so its items stay put as it fades. */
  const [touchSelected, setTouchSelected] = useState(NOTHING_SELECTED);
  /** Read as the finger lands: the tap that follows may clear the selection. */
  const pressed = useRef<Selected | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);

  const read = useCallback(() => (ref.current ? selectedIn(ref.current) : NOTHING_SELECTED), []);
  const quote = useContext(MessageRepliesContext)?.quote;
  useEffect(() => offerForSelection({
    box: () => ref.current,
    selects: (range) => Boolean(ref.current && rangeWithin(ref.current, range)),
    markdown: () => read().markdown,
    quote,
  }), [read, quote]);

  const showTouch = useCallback(() => {
    setTouchSelected(pressed.current ?? read());
    pressed.current = null;
    const rect = trigger.current?.getBoundingClientRect();
    if (rect) {
      setTouchAt({ left: rect.left, top: rect.top, width: rect.width, height: rect.height });
    }
    setTouchOpen(true);
  }, [read]);

  const onPointerDown = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    pressedWith.current = event.pointerType;
  }, []);

  const onContextMenu = useCallback((event: ReactMouseEvent<HTMLElement>) => {
    // Answered already by an item inside this one, or asked over something
    // drawn elsewhere on the page.
    if (event.defaultPrevented || !event.currentTarget.contains(event.target as Node)) return;
    if (hasItsOwnMenu(event.target)) return;
    // A long press on a phone. Preventing it would cancel the text selection.
    if (isTouchScreen() && pressedWith.current !== 'mouse') return;
    event.preventDefault();
    setAsked({ x: event.clientX, y: event.clientY, selected: selectedIn(event.currentTarget) });
  }, []);

  const onCopy = useCallback((event: ReactClipboardEvent<HTMLElement>) => {
    if (event.defaultPrevented) return;
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount === 0) return;
    const ranges = Array.from({ length: selection.rangeCount }, (_, i) => selection.getRangeAt(i));
    const hasStamp = ranges.some((range) => Boolean(range.cloneContents().querySelector('[data-message-stamp]')));
    if (!hasStamp) return;
    const written = isTouchScreen() ? selectionWithAddresses(ranges) : null;
    const contents = selectedContents(ranges);
    event.clipboardData.setData('text/plain', written?.text ?? drawnToPlain(contents));
    event.clipboardData.setData('text/html', written?.html ?? contents.innerHTML);
    event.preventDefault();
  }, []);

  const stamp: ReactNode = touch ? (
    <span data-message-stamp="" className="select-none leading-none">
      <Button
        ref={trigger}
        type="button"
        variant="dim"
        size="none"
        className={cn(
          'inline-flex items-center justify-center rounded-sm leading-none',
          label ? 'px-0.5 py-0.5' : 'h-4 w-6 px-0',
        )}
        data-reach="band"
        aria-haspopup="menu"
        aria-expanded={touchOpen}
        aria-label={label ? `${name}, ${label}` : name}
        data-testid="message-actions"
        // The menu's own trigger opens as a finger lands, which is also how
        // a scroll starts. A click is a finished tap.
        onPointerDown={(event) => {
          event.preventDefault();
          event.stopPropagation();
          pressed.current = read();
        }}
        onPointerCancel={() => { pressed.current = null; }}
        onClick={(event) => {
          event.stopPropagation();
          showTouch();
        }}
      >
        {at !== null ? (
          <ItemTime at={at} tooltip={false} />
        ) : (
          <MoreHorizontal className="size-3.5" aria-hidden="true" />
        )}
      </Button>
    </span>
  ) : at !== null ? (
    <span data-message-stamp="" className="select-none leading-none">
      <ItemTime at={at} />
    </span>
  ) : null;

  return {
    box: { ref, onContextMenu, onPointerDown, onCopy },
    stamp,
    stampWidth: stampWidthPx(label),
    menu: (
      <>
        {asked && (
          <DropdownMenu open modal={false} onOpenChange={(now) => { if (!now) setAsked(null); }}>
            <PointerAnchor at={{ left: asked.x, top: asked.y }} />
            <DropdownMenuContent align="start" side="bottom" sideOffset={0} className="w-64" data-testid="message-menu">
              {items(asked.selected)}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
        {touch && (
          <DropdownMenu open={touchOpen} modal={false} onOpenChange={(now) => { if (!now) setTouchOpen(false); }}>
            <PointerAnchor at={touchAt} />
            <DropdownMenuContent
              align="end"
              side="bottom"
              sideOffset={4}
              className="w-64"
              data-testid="message-menu"
              // A menu still fading out counts this tap as one outside it, and
              // would close the menu the tap has just opened again.
              onPointerDownOutside={(event) => {
                if (trigger.current?.contains(event.detail.originalEvent.target as Node)) event.preventDefault();
              }}
            >
              {items(touchSelected)}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </>
    ),
  };
}

/**
 * An item of the chat that is not a message (a tool call, a permission request,
 * a notice), with a menu that copies its link. `ItemStamp` and `StampedLine`
 * draw the button that opens the menu on a touch screen.
 *
 * Where nothing can be linked to, such as a subagent's pane, the item is drawn
 * without one.
 */
export function ItemActions({ linkId, at = null, children }: { linkId: string; at?: number | null; children: ReactNode }) {
  const replies = useContext(MessageRepliesContext);
  if (!replies) return children;
  return <LinkedItem linkId={linkId} at={at} linkTo={replies.linkTo}>{children}</LinkedItem>;
}

function LinkedItem({ linkId, at, linkTo, children }: {
  linkId: string;
  at: number | null;
  linkTo: MessageReplies['linkTo'];
  children: ReactNode;
}) {
  const touch = useTouchScreen();
  const actions = useActions({
    at,
    name: 'Item actions',
    items: (selected) => (
      <>
        <SelectionItems selected={selected} />
        <CopyLinkItem link={linkTo(linkId)}>Copy link</CopyLinkItem>
        <TimeLabel at={at} />
      </>
    ),
  });
  return (
    <>
      <div {...actions.box}>
        <ItemActionsButton.Provider value={touch ? actions.stamp : null}>{children}</ItemActionsButton.Provider>
      </div>
      {actions.menu}
    </>
  );
}

function CopyLinkItem({ link, children }: { link: string; children: ReactNode }) {
  return (
    <DropdownMenuItem
      data-testid="message-menu-copy-link"
      onSelect={() => copyAndSay(new URL(link, window.location.origin).toString(), 'Link copied')}
    >
      <Link />
      {children}
    </DropdownMenuItem>
  );
}

/** When the item appeared, in full. */
function TimeLabel({ at }: { at: number | null }) {
  if (at === null) return null;
  return (
    <>
      <DropdownMenuSeparator />
      <DropdownMenuLabel
        data-testid="message-menu-time"
        className="text-xs font-normal tabular-nums text-muted-foreground"
      >
        {fullTimestamp(at)}
      </DropdownMenuLabel>
    </>
  );
}

/** What can be done with the text selected in an item. */
function SelectionItems({ selected }: { selected: Selected }) {
  if (!selected.text) return null;
  return (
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
  );
}

/** The two ways to fork a chat, the same in every menu that has them. */
export function ForkItems({ disabled, onFork }: { disabled?: boolean; onFork: (choose: boolean) => void }) {
  return (
    <>
      <DropdownMenuItem data-testid="menu-fork" disabled={disabled} onSelect={() => onFork(false)}>
        <GitFork aria-hidden="true" /> Fork in new chat
      </DropdownMenuItem>
      <DropdownMenuItem data-testid="menu-fork-provider" disabled={disabled} onSelect={() => onFork(true)}>
        <ArrowLeftRight aria-hidden="true" /> Fork with another provider…
      </DropdownMenuItem>
    </>
  );
}

/** What can be done with a message, and with the text selected in it. */
function MessageMenuItems({ item, selected }: { item: Message; selected: Selected }) {
  const replies = useContext(MessageRepliesContext);
  return (
    <>
      <SelectionItems selected={selected} />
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
          <CopyLinkItem link={replies.linkTo(linkIdOf(item))}>Copy link to message</CopyLinkItem>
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
          {/* A subagent's messages are not the chat's own conversation. */}
          {!item.parentId && (
            <>
              <DropdownMenuSeparator />
              <ForkItems onFork={(choose) => replies.fork(item, choose)} />
            </>
          )}
        </>
      )}
      <TimeLabel at={timestampOf(item)} />
    </>
  );
}
