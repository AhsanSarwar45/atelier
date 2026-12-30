/**
 * The one terminal window, with a tab for each shell in it.
 *
 * This is the view of `terminal-shells.tsx`: that file decides what shells
 * there are and what happens to them, and this one draws them inside the
 * floating chrome from `terminal-window.tsx`. `Terminals` is what the app
 * mounts, once, around everything (`src/app/layout.tsx`).
 *
 * ## A hidden tab is hidden, never unmounted
 *
 * Every tab's pane stays mounted for as long as its tab exists, and switching
 * tabs only changes which one is displayed. `TerminalPane` builds its terminal
 * and its socket in an effect and destroys both in that effect's cleanup, on
 * purpose and for good reasons of its own — so unmounting a pane to hide it
 * would drop the socket, discard everything the shell had printed and put
 * the user back at the bottom of a screen they had scrolled up from. Hiding
 * costs a box with no size, which is a state the pane is built to sit in
 * quietly: it measures nothing until it has a size again.
 *
 * The same reasoning is why a closed window is hidden rather than taken down.
 * Once a shell has been opened the window stays in the page, showing or not,
 * and the sockets stay attached with it; it goes only when the last tab is
 * closed and there is nothing left to keep.
 */
'use client';

import { useCallback, useState, type ReactNode } from 'react';

import dynamic from 'next/dynamic';

import { Plus } from 'lucide-react';

import { ToolButton } from '@/components/shell';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import motion from '@/workbench/chat-motion.module.css';

import { HistoryButton, HistoryPanel } from './terminal-history';
import { TerminalShells, useTerminalShells } from './terminal-shells';
import { TerminalWindow } from './terminal-window';
// The terminal itself (xterm and its renderer) is fetched when the first shell
// opens, not with every screen: the tabs mount on every page and almost no
// visit opens a shell (bw-fbzd.4).
const TerminalPane = dynamic(() => import('./terminal-pane').then((m) => m.TerminalPane), { ssr: false });

/**
 * What a tab is called: the last part of the folder its shell started in.
 *
 * The whole path is too long for a tab and the interesting end of it is the
 * last segment, which is the project. A shell that named no folder is the one
 * the server started at home, and `~` is what home is called on the only kind
 * of screen this app draws.
 */
export function tabName(folder: string | null): string {
  if (!folder) return '~';
  return folder.split(/[\\/]/).filter(Boolean).pop() ?? '/';
}

/** The whole path, for the tooltip and for whoever is listening rather than looking. */
function tabWhere(folder: string | null): string {
  return folder ?? 'your home folder';
}

/** The row of tabs, under the window's own bar. */
/**
 * The byte a Ctrl-C is: the line discipline turns it into an interrupt for
 * whatever has the foreground of the shell.
 */
const INTERRUPT = '\x03';

function TabStrip({ searching, onSearch }: { searching: boolean; onSearch: () => void }) {
  const { tabs, active, select, closeTab, openTab, opening, typeInto } = useTerminalShells();
  return (
    // Taken with the mouse or with Enter and Space; the arrow keys only walk
    // along the row, so passing a shell does not pull the keyboard into it.
    <Tabs value={active ?? ''} onValueChange={select} activationMode="manual">
      <TabsList variant="strip" aria-label="Shells" data-testid="terminal-tab-strip">
        {tabs.map((tab) => (
          // The name and the cross are two controls side by side rather than
          // one inside the other: the library's closable tab keeps them apart,
          // because a button inside a button is neither valid nor operable, and
          // closing a tab is not a way of selecting it.
          <Tooltip key={tab.id} label={tabWhere(tab.folder)}>
            <TabsTrigger
              value={tab.id}
              data-testid="terminal-tab"
              onClose={() => closeTab(tab.id)}
              // Named by the folder rather than by the short name on the tab:
              // two shells in two projects called `web` are one tab apart, and
              // this is the label somebody closing one by ear hears.
              closeLabel={`Close terminal in ${tabWhere(tab.folder)}`}
            >
              <span className="max-w-40 truncate">{tabName(tab.folder)}</span>
            </TabsTrigger>
          </Tooltip>
        ))}
        <div className="flex shrink-0 items-center px-1">
          <ToolButton
            icon={<Plus />}
            label="New terminal"
            onClick={openTab}
            busy={opening}
            size="2xs"
          />
        </div>
        {/*
          * Pushed to the far end, away from the crosses. It is the one control on
          * this strip that does not open or close anything, and a button that
          * searched sitting next to a row of buttons that close is a button
          * somebody presses by accident on the way to the wrong one.
          */}
        <div className="ml-auto flex shrink-0 items-center gap-1 pl-2 pr-2">
          {/*
            * The only way to stop a running command used to be a Ctrl key, which
            * a phone does not have: a command that would not stop could not be
            * stopped at all from a phone, and closing the tab kills the whole
            * shell rather than the one thing running in it (bw-ad3r.10). The
            * bytes already have a road — the pane publishes its own `type` to the
            * shells context — so this only has to say the word.
            *
            * On the strip rather than down by the keyboard because the strip is
            * always in view: a key bar pinned to the bottom would sit under the
            * on-screen keyboard unless it tracked the inset, and the user who
            * needs this most is the one who cannot get the keyboard up at all.
            * Shown on every screen: a keyboard can send this, but a trackpad in
            * a full-screen terminal does not always have one.
            */}
          <ToolButton
            // Its own name, not an icon for it. `^C` is what a terminal prints
            // when it takes an interrupt and what every person who has ever
            // needed one is looking for; no glyph carries that, and the drawing
            // this started as — a bare diagonal stroke — said nothing at all.
            icon={<span aria-hidden className="font-mono text-[10px] leading-none">^C</span>}
            label="Interrupt (Ctrl+C)"
            data-testid="terminal-interrupt"
            disabled={!active}
            onClick={() => {
              if (active) typeInto(active, INTERRUPT);
            }}
            size="xs"
            className="h-5 w-auto px-1.5"
          />
          <HistoryButton open={searching} onOpen={onSearch} />
        </div>
      </TabsList>
    </Tabs>
  );
}

/** The window itself, once there is anything to put in it. */
function TabbedTerminal() {
  const { showing, kept, active, hide, typeInto } = useTerminalShells();
  /**
   * Whether the history panel is over the grid.
   *
   * Stored here rather than inside the panel because the pane below needs to know
   * too: `focused` going false while the search is open is what keeps the grid
   * from pulling the keyboard back out of the search box, and its going true
   * again on close is what puts the keyboard back in the shell with the line
   * that was just picked already on the prompt. One piece of state doing both
   * halves, so they cannot disagree.
   */
  const [searching, setSearching] = useState(false);

  const put = useCallback(
    (command: string) => {
      if (active) typeInto(active, command);
    },
    [active, typeInto],
  );

  const close = useCallback(() => setSearching(false), []);
  // Nothing at all until a shell has been opened; after that it stays, because
  // what is in it is attached to something that is still running.
  if (!showing && !kept.length) return null;

  return (
    <TerminalWindow title="Terminal" onClose={hide} className={showing ? motion.terminal : 'hidden'}>
      <div className="flex h-full flex-col">
        <TabStrip searching={searching} onSearch={() => setSearching((was) => !was)} />
        <div className="relative min-h-0 flex-1">
          {/* Every open shell, not only this project's: see the note at the top. */}
          {kept.map((tab) => (
            <div
              key={tab.id}
              data-testid="terminal-tab-body"
              data-shell={tab.id}
              // The attribute as well as the class, so that the tab is hidden
              // by the page's own rules and not only by ours.
              hidden={tab.id !== active}
              className={cn('absolute inset-0', tab.id !== active && 'hidden')}
            >
              {/*
                * Which pane holds the keyboard. A hidden tab is still a mounted
                * pane (see the note at the top of this file), so "the tab that
                * is chosen" is not enough on its own: a window that has been
                * closed is only hidden too, and its grid must not keep taking
                * presses meant for the page.
                */}
              <TerminalPane shellId={tab.id} focused={showing && tab.id === active && !searching} />
            </div>
          ))}
          {searching && active && <HistoryPanel onPick={put} onClose={close} />}
        </div>
      </div>
    </TerminalWindow>
  );
}

/**
 * The app's shells and the window they are drawn in, wrapped around everything.
 *
 * One mount, in the root layout, because there is one window however many
 * screens can open it. The window draws itself into the body wherever it is
 * written, so where this sits in the tree decides nothing but who can reach the
 * context — which is everybody.
 */
export function Terminals({ children }: { children: ReactNode }) {
  return (
    <TerminalShells>
      {children}
      <TabbedTerminal />
    </TerminalShells>
  );
}
