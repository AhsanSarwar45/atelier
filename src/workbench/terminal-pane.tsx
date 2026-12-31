/**
 * One live shell, drawn: a grid of characters and the socket that fills it.
 *
 * This is the inside of a terminal and nothing around it. It is handed the id
 * of a shell that already exists — opened over HTTP by whoever owns the tabs —
 * and its whole job is to attach to that shell, draw everything it prints, and
 * send back everything the user does. It draws no chrome, keeps no list, and
 * decides nothing about when a shell should exist: `server/src/terminal/routes.rs`
 * says why those are a different lifetime from this one, and the floating window
 * in `terminal-window.tsx` is what a pane like this gets put inside.
 *
 * ## Built fresh, torn down whole
 *
 * Everything the pane owns — the terminal, its addon, the socket, the observer —
 * is made inside one effect and destroyed in that effect's cleanup. Nothing is
 * created once and reused, and nothing outlives the mount that made it.
 *
 * That is not tidiness, it is the only shape that survives React. In development
 * React mounts a component, unmounts it and mounts it again straight away, so a
 * terminal built outside the effect (or built inside it and not disposed) leaves
 * a dead grid in the page under the live one and a second socket on the shell,
 * and what the user then types goes to a terminal nobody can see. It is the
 * single most common way a terminal in React goes wrong (xtermjs/xterm.js#4978).
 * The test beside this file renders the pane under `StrictMode` for that reason
 * and counts what is left: one grid, one socket.
 *
 * ## Bytes, never text
 *
 * Every frame that arrives is handed to the terminal exactly as it came, as
 * bytes. Nothing here decodes anything, and that is load-bearing rather than
 * lazy. A character outside ASCII is several bytes, an escape sequence is a run
 * of them, and the server makes no promise about where one frame ends — it hands
 * on whatever it read from the pseudo-terminal (`server/src/terminal/stream.rs`).
 * Decode each frame on its own and a character split across two of them becomes
 * two replacement characters, and a colour or cursor sequence split across two
 * becomes a screen that is wrong from that point on. The terminal's own parser
 * holds the half it has and finishes it when the rest arrives, so the only
 * correct thing to do with a frame is to pass it along untouched.
 *
 * The same split decides which way each kind of message travels. Upwards,
 * keystrokes are binary because they are not text: an arrow key is `\x1b[A` and
 * a paste can carry any byte at all, and a text frame must be valid UTF-8 or the
 * connection is at fault. Text frames are therefore free for the small JSON
 * messages that are ours — currently only the shape of the grid.
 *
 * A text frame arriving the other way is a message from a server that knows
 * something this pane does not. It is ignored, and deliberately: the protocol's
 * stance is that a browser and a server one version apart should lose the
 * feature they disagree about, not the terminal.
 *
 * ## Measured only when there is something to measure
 *
 * How many characters fit is worked out from the size of this pane's own box,
 * and only when that box has one. A pane inside a closed tab, a hidden window or
 * a panel that has not been laid out yet is zero by zero, and asking the fit
 * addon to divide that by the width of a character gives a shape that is not
 * wrong so much as meaningless — which is then sent to the shell, and every
 * program in it draws itself for a window that does not exist. So the observer
 * that watches the box does nothing at all until the box has real size.
 */
'use client';

import { useEffect, useRef } from 'react';

import { ClipboardAddon } from '@xterm/addon-clipboard';
import { FitAddon } from '@xterm/addon-fit';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { Terminal } from '@xterm/xterm';

import { apiUrl } from '@/lib/api-base';
import { cn } from '@/lib/utils';

import { useTerminalShells } from './terminal-shells';
import { clipboardKeys, meansToOpen, openLink, resyncScrollbar, shellClipboard, touchScroll } from './terminal-shortcuts';

import '@xterm/xterm/css/xterm.css';

/** How big the grid is, in characters — which is the only unit a shell knows. */
type Shape = { cols: number; rows: number };

/**
 * The face the grid is drawn in: the stack Tailwind's `font-mono` resolves to,
 * so a terminal is the same monospace as every other piece of it in the app,
 * with the icons a shell prompt is drawn with behind it.
 *
 * A prompt anybody has taken ten minutes over is built from characters in the
 * private use area — the arrow between two powerline segments, a branch, a
 * folder, the logo of the distribution — and nothing in a system font stack
 * draws a single one of them. What the user gets instead is a row of hollow
 * boxes where their prompt should be, which is what this stack is here to fix.
 *
 * The icon face goes last but one, and that placement is the whole design. A
 * browser chooses a font per character and not per line, so every letter,
 * digit and rule in the output is still drawn by the monospace ahead of it,
 * and only the characters none of those has fall through to the icons. That
 * face is icons and nothing else — 10,624 characters, no letters, not even a
 * space — so put it first and the grid would be sized against a font that
 * cannot draw one character of what the shell prints.
 *
 * It is the app's to serve rather than the user's to have installed: this
 * terminal is meant to be opened from the other end of the house, and the
 * fonts on that machine are not ours to arrange. `src/app/globals.css` holds
 * the `@font-face`; `public/fonts/` holds the file it names.
 */
const GRID_FONT =
  'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", "Courier New", "Symbols Nerd Font Mono", monospace';

/** The icon face on its own, as a font shorthand, for asking that it be fetched. */
const ICON_FONT = '12px "Symbols Nerd Font Mono"';

/**
 * A character to ask for it by: the arrow that ends a powerline segment.
 *
 * Named rather than left to default, because the default is a space and this
 * face has no space in it — asking for a character it certainly has is asking
 * the question that was meant.
 */
const ICON_SAMPLE = '\ue0b0';

/**
 * Where the socket for one shell is.
 *
 * Built the way the app's other socket is built (`live-wire.ts`): the path
 * through `apiUrl` so a browser pointed at a backend elsewhere reaches it,
 * resolved against the page it is on, and then the scheme swapped. Which of
 * `ws` and `wss` that gives falls out of whether the page itself is secure,
 * which is the only answer that can be right — a page on `https` may not open
 * a plain socket at all.
 */
function streamUrl(shellId: string): string {
  const path = apiUrl(`/api/terminal/${encodeURIComponent(shellId)}/stream`);
  const absolute = /^https?:/i.test(path) ? path : new URL(path, window.location.href).toString();
  return absolute.replace(/^http/i, 'ws');
}

export function TerminalPane({
  shellId,
  focused = false,
  className,
}: {
  /**
   * The shell to attach to, as `POST /api/terminal` named it. Changing it is
   * the same as unmounting and mounting again: the old terminal and its socket
   * go, and a new pair is built for the new shell.
   */
  shellId: string;
  /**
   * Whether this pane is the one the user is looking at: its tab is the
   * chosen one and the window is open. The grid takes the keyboard while that
   * is true, and it has to be told rather than work it out, because a hidden
   * tab is a mounted pane and a pane that focused itself on mount would pull
   * the keyboard out of the tab the user is actually in.
   */
  focused?: boolean;
  /** Whatever the caller needs on the box; it fills whatever it is put in. */
  className?: string;
}) {
  const host = useRef<HTMLDivElement | null>(null);
  const { offerTyping: offer } = useTerminalShells();
  /**
   * The grid, for the effect below. The one that builds it cannot also be the
   * one that focuses it: it is keyed on the shell and must not tear a terminal
   * down and build another every time a tab is switched to and away from.
   */
  const grid = useRef<Terminal | null>(null);

  useEffect(() => {
    const box = host.current;
    // No box means no mount, and no `WebSocket` means this is not a browser —
    // a server render or a test bench. Either way there is nothing to attach.
    if (!box || typeof WebSocket === 'undefined') return;

    // No theme is given, so the grid keeps xterm's own colours rather than the
    // app's. The sixteen ANSI colours are what the programs inside it draw
    // with, and a grid repainted in a light theme makes half of them
    // unreadable. The app's scale dresses the box around it instead.
    //
    // The rest is what a desktop terminal does without being asked:
    // `terminal-shortcuts.ts` says why each of those is here.
    let lastPointer = 'mouse';
    const opens = (event: MouseEvent, uri: string): void => {
      if (meansToOpen(event, lastPointer)) openLink(uri);
    };
    const term = new Terminal({
      cursorBlink: true,
      fontFamily: GRID_FONT,
      scrollback: 10_000,
      // The Unicode 11 widths below are a proposed API in xterm's terms.
      allowProposedApi: true,
      // A link a program wrote as a link (OSC 8), not one recognised in text.
      linkHandler: { activate: opens },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon(opens));
    // Lets a program in the shell — tmux, vim over ssh — set the clipboard.
    term.loadAddon(new ClipboardAddon(undefined, shellClipboard));
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = '11';
    term.attachCustomKeyEventHandler(clipboardKeys(() => term.hasSelection()));
    term.open(box);
    grid.current = term;
    const pointed = (event: PointerEvent): void => {
      lastPointer = event.pointerType;
    };
    box.addEventListener('pointerdown', pointed, true);
    const screenEl = box.querySelector<HTMLElement>('.xterm-screen');
    const stopTouchScroll = screenEl ? touchScroll(term, screenEl) : () => {};

    /**
     * The icon face, fetched, and then the grid drawn again.
     *
     * A terminal draws a line when the line changes and leaves it alone after
     * that, and xterm redraws nothing of its own accord when a web font turns
     * up late. So the prompt printed in the first moments of a shell — which is
     * every prompt, the one at the top of the screen — keeps whatever was drawn
     * for it before the file arrived, for as long as it is on the screen. The
     * second half of this is therefore not a precaution: without it the user
     * sees the boxes anyway, and only a line they type themselves comes out
     * right.
     *
     * Nothing happens where there is no font loading API to ask. That is jsdom,
     * where these are tested, and any browser old enough not to have one — and
     * a browser that cannot be asked has already drawn the page with what it
     * had.
     */
    let live = true;
    document.fonts
      ?.load(ICON_FONT, ICON_SAMPLE)
      .then(() => {
        // Only for the mount that is still the live one. React builds this
        // twice in development, and the terminal the first one made is disposed
        // long before a two-megabyte file comes back.
        if (live) term.refresh(0, term.rows - 1);
      })
      .catch(() => {
        // A face that never arrives is a prompt drawn in boxes, which is where
        // this started. It is not a reason to lose the terminal.
      });

    const socket = new WebSocket(streamUrl(shellId));
    // Set before anything can arrive. Without it a browser hands over each
    // frame as a `Blob`, which can only be read back asynchronously — and
    // frames read back out of order are a screen drawn in the wrong order.
    socket.binaryType = 'arraybuffer';
    const keystrokes = new TextEncoder();

    /**
     * The last shape honestly measured, and the last one this socket was told.
     * Two rather than one, so that a shape measured while the socket was still
     * connecting is still sent the moment it opens, and a shape the shell
     * already has is not sent twice.
     */
    let measured: Shape | null = null;
    let told: Shape | null = null;

    const tellShape = (): void => {
      if (!measured || socket.readyState !== WebSocket.OPEN) return;
      if (told && told.cols === measured.cols && told.rows === measured.rows) return;
      told = measured;
      socket.send(JSON.stringify({ type: 'resize', cols: measured.cols, rows: measured.rows }));
    };

    /**
     * What the pane is worth in characters, asked of the box it is in.
     *
     * The guard is the point of the whole function: a box with no size is not a
     * small terminal, it is a terminal that has not been shown yet, and the two
     * have to be told apart here because nothing downstream can.
     */
    /**
     * The scrollbar set from the view, once the frame after a change has been
     * drawn — `resyncScrollbar` says why xterm needs telling. After the frame
     * because the bar is sized from the canvas, and a pane just shown again
     * has not drawn its canvas yet.
     */
    let resync: number | null = null;
    const resyncSoon = (): void => {
      if (resync !== null || typeof requestAnimationFrame === 'undefined') return;
      resync = requestAnimationFrame(() => {
        resync = null;
        if (live) resyncScrollbar(term);
      });
    };

    let pendingResize: Animation | undefined;
    const measure = (): void => {
      // Maximize and restore should reflow shell output once, at the final
      // size. Dragging a divider still fits the grid on every resize.
      const resize = box.closest('[data-terminal-window]')?.getAnimations?.()
        .find(action => action.id === 'atelier-terminal-resize' && action.playState === 'running');
      if (resize) {
        if (pendingResize !== resize) {
          pendingResize = resize;
          const finish = () => { if (live && pendingResize === resize) measure(); };
          void resize.finished.then(finish, finish);
        }
        return;
      }
      pendingResize = undefined;
      const { width, height } = box.getBoundingClientRect();
      if (width <= 0 || height <= 0) return;
      fit.fit();
      measured = { cols: term.cols, rows: term.rows };
      tellShape();
      // Also when the shape did not change: a hidden tab shown again is the
      // same shape with a bar sized while nothing was drawn.
      resyncSoon();
    };

    const type = (typed: string): void => {
      if (socket.readyState !== WebSocket.OPEN) return;
      socket.send(keystrokes.encode(typed));
    };

    term.onData(type);
    // Everything else that wants a line typed at this shell — the history
    // panel, so far — goes through the same function the keyboard does, so
    // there is one way into this socket rather than two.
    offer(shellId, type);

    // Whatever else moved the grid — the fit above, or a font that finished
    // loading under it — the shell is told the shape the grid actually took.
    term.onResize(({ cols, rows }) => {
      measured = { cols, rows };
      tellShape();
      resyncSoon();
    });

    socket.onopen = () => tellShape();
    socket.onmessage = (frame) => {
      // Bytes are the shell talking; anything else is a message from a server
      // that knows something this pane does not, and is not a reason to stop
      // drawing the shell.
      if (!(frame.data instanceof ArrayBuffer)) return;
      term.write(new Uint8Array(frame.data));
    };

    const watcher = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => measure());
    watcher?.observe(box);
    // Asked once directly as well, because a pane that is already laid out when
    // it mounts should not wait for an observer to come round to saying so.
    measure();

    return () => {
      live = false;
      if (resync !== null) cancelAnimationFrame(resync);
      offer(shellId, null);
      box.removeEventListener('pointerdown', pointed, true);
      stopTouchScroll();
      watcher?.disconnect();
      // Unhooked before the close, so a frame already on its way in cannot be
      // written to a terminal that is about to be disposed.
      socket.onopen = null;
      socket.onmessage = null;
      socket.close();
      grid.current = null;
      // Takes the grid out of the box with it, along with every listener above.
      term.dispose();
    };
  }, [shellId, offer]);

  /**
   * The keyboard, handed to the grid whenever this pane becomes the one on
   * screen.
   *
   * Without this the window opens with the keyboard on its own frame — the
   * `div` that `terminal-window.tsx` focuses — and every press goes to the page
   * behind it instead of to the shell. What that looks like is a terminal with
   * no history and no completion: up-arrow moves the selection on the board,
   * Tab walks the browser's focus out of the window, and only a reader who
   * thinks to click on the grid first gets a shell that answers at all. The
   * window's own focus is written to stand down for exactly this — it takes the
   * keyboard only when nothing inside it already has — so this is the half of
   * that arrangement that was missing rather than a second claim on it.
   *
   * It runs again on every change of `focused`, which is what makes switching
   * tabs put the keyboard in the tab switched to, and reopening a hidden window
   * put it back in the grid.
   */
  useEffect(() => {
    if (!focused) return;
    grid.current?.focus();
  }, [focused]);

  return (
    <div
      ref={host}
      data-testid="terminal-pane"
      // A drag on the grid is the terminal's to scroll (`touchScroll`), never
      // the page's, and never a pull to refresh.
      className={cn('h-full w-full touch-none overflow-hidden overscroll-contain bg-surface-base', className)}
    />
  );
}
