/**
 * The window: two bars that never move, and one box of work beneath them.
 *
 * The first bar is the project — where you are and how to leave. The second is
 * the tabs, and a slot the open tab fills with its own tools. Everything else
 * is the work, and it is the only thing allowed to scroll: the shell is exactly
 * the height of the window and clips, so a pane that overflows scrolls inside
 * itself instead of carrying the bars off the top of the screen. On a phone
 * "the window" means the part of it the keyboard is not standing on
 * (`src/lib/keyboard-inset.ts`).
 *
 * Design: docs/designs/app-shell.md.
 */
'use client';

import { createContext, forwardRef, useContext, useEffect, useState, type ReactNode } from 'react';

import Link from 'next/link';

import { ArrowLeftRight, Menu, Settings, Smartphone, SquareTerminal } from 'lucide-react';

import { GlobalSettingsButton } from '@/components/global-settings-button';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Portal } from '@/components/ui/portal';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { watchKeyboard } from '@/lib/keyboard-inset';
import { cn } from '@/lib/utils';
import { useWindowEdge } from '@/lib/window-edges';
import { SiftLink, SiftMenuItem } from '@/sift/menu';
import { switchServer, useAndroidAppOffer, useInsideAndroidApp } from '@/workbench/android-app';
import { useTerminalShells } from '@/workbench/terminal-shells';

interface Slot {
  node: HTMLElement | null;
  /** Before the tab selector: a control that opens something beside the tab, not on it. */
  lead: HTMLElement | null;
  /** Hard against the right edge: the same, for something that opens on that side. */
  trail: HTMLElement | null;
  activeTab: string | null;
}

const ToolSlot = createContext<Slot>({ node: null, lead: null, trail: null, activeTab: null });

/**
 * `data-shell-bar` is the count the acceptance suite reads: two, and a third
 * cannot appear without saying so.
 */
const BAR = 'flex h-12 shrink-0 items-center gap-2 border-b border-border/40 bg-background/80 px-3';

/**
 * The way to a shell, beside the way out to settings.
 *
 * There is one terminal window in the app and one set of shells in it
 * (`src/workbench/terminal-shells.tsx`), so this opens rather than creates: on
 * the board, in the chat and on the project list it is the same window with the
 * same things still running in it. It closes nothing — that is the cross on a
 * tab, and only that.
 *
 * Written here rather than in a file of its own because a `ToolButton` is the
 * one-control idiom of these bars and it is declared in this file; a button
 * next door that reached back for it would put a circle in the imports.
 */
function TerminalButton() {
  const { show } = useTerminalShells();
  return <ToolButton icon={<SquareTerminal />} label="Terminal" onClick={show} data-testid="open-terminal" />;
}

/** Only in the Android app: a browser has an address bar. */
function SwitchServerButton() {
  if (!useInsideAndroidApp()) return null;
  return <ToolButton icon={<ArrowLeftRight />} label="Switch server" onClick={switchServer} data-testid="switch-server" />;
}

/**
 * The same two ways out, folded into one button on a phone.
 *
 * A phone's first bar has to hold the project's name, and two buttons at the
 * end of it were taking eighty points off a row that had none to spare
 * (bw-rpgh.3). Folded, they cost forty and the name reads. On a wide screen
 * there is room for both and the pair stays in plain sight, so this is drawn
 * only under the `md` break and the pair only above it.
 */
function ShellMenu({ settings, pages }: { settings: string; pages: boolean }) {
  const { show } = useTerminalShells();
  const insideApp = useInsideAndroidApp();
  const offersApp = useAndroidAppOffer();
  return (
    <HamburgerMenu data-testid="shell-menu" contentTestId="shell-menu-items" className="w-44">
      {pages && <SiftMenuItem />}
      <DropdownMenuItem data-testid="shell-menu-terminal" onSelect={() => show()}>
        <SquareTerminal aria-hidden="true" /> Terminal
      </DropdownMenuItem>
      <DropdownMenuItem asChild data-testid="shell-menu-settings">
        <Link href={settings}>
          <Settings aria-hidden="true" /> Settings
        </Link>
      </DropdownMenuItem>
      {offersApp && (
        <DropdownMenuItem asChild data-testid="shell-menu-install-app">
          <Link href="/settings?section=android-app">
            <Smartphone aria-hidden="true" /> Install app
          </Link>
        </DropdownMenuItem>
      )}
      {insideApp && (
        <DropdownMenuItem data-testid="shell-menu-switch-server" onSelect={switchServer}>
          <ArrowLeftRight aria-hidden="true" /> Switch server
        </DropdownMenuItem>
      )}
    </HamburgerMenu>
  );
}

/**
 * The way to a shell and the way out to settings end every bar, drawn here
 * rather than by each page: a control the pages hand in themselves is one a new
 * page forgets, and one every page places differently. The pair is pushed to
 * the right edge together — one `ml-auto` between them and the page's own
 * contents, because two of them would share out the free space and leave the
 * two buttons at opposite ends of the bar.
 */
export function ShellLinks({
  settings = '/settings',
  pages = true,
}: {
  /** The settings that belong to this page. */
  settings?: string;
  /** The links to the app's own pages, which such a page leaves out itself. */
  pages?: boolean;
}) {
  return (
    <div className="ml-auto flex shrink-0 items-center gap-1">
      <div className="hidden items-center gap-1 md:flex">
        {pages && <SiftLink />}
        <TerminalButton />
        <SwitchServerButton />
        <GlobalSettingsButton href={settings} />
      </div>
      <div className="md:hidden">
        <ShellMenu settings={settings} pages={pages} />
      </div>
    </div>
  );
}

/**
 * The window itself, for a page with a bar of its own.
 *
 * It is the height of the window less whatever the keyboard is standing on.
 * `100dvh` alone is the whole window on a phone whether the keyboard is up or
 * not, which is how the composer — the last thing in the box of work — came to
 * be drawn underneath it (bw-e3dw.6).
 */
export function ShellFrame({ children }: { children: ReactNode }) {
  useEffect(watchKeyboard, []);
  return (
    <div
      data-testid="shell"
      className="flex h-[calc(100dvh-var(--keyboard-inset,0px))] flex-col overflow-hidden bg-surface-base"
    >
      {children}
    </div>
  );
}

/**
 * The app's one hamburger: whatever a narrow screen has no room to show sits
 * behind this button, wherever in the app that happens. Its items are the
 * caller's; the button, its icon and where the list opens are not, so every
 * folded menu looks and behaves the same.
 */
export function HamburgerMenu({
  label = 'Menu',
  active = false,
  className,
  contentTestId,
  onCloseAutoFocus,
  children,
  'data-testid': testId,
}: {
  label?: string;
  /** Something folded inside is switched on, so the button shows it. */
  active?: boolean;
  /** Classes for the list that opens. */
  className?: string;
  contentTestId?: string;
  onCloseAutoFocus?: (event: Event) => void;
  children: ReactNode;
  'data-testid'?: string;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <ToolButton icon={<Menu />} label={label} selected={active} data-testid={testId} />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        className={cn('w-56', className)}
        data-testid={contentTestId}
        onCloseAutoFocus={onCloseAutoFocus}
      >
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function Shell({
  bar,
  barClassName,
  tabs,
  toolbar,
  activeTab,
  children,
}: {
  /** The project bar's contents: back, the name, its menu, and what follows the user. */
  bar: ReactNode;
  /** What a theme adds to the project bar, and nothing else. */
  barClassName?: string;
  /** The tab selector. Omitted on a screen whose project has no board — the bar stays. */
  tabs?: ReactNode;
  /**
   * Draw the second bar. A screen with tabs always has one; a screen without
   * them asks for it when its tools live there anyway. Without this the bar
   * was tied to the tab selector, so a project with no board lost the chat's
   * own filter and branch controls along with the two tabs it never had
   * (bw-1wak).
   */
  toolbar?: boolean;
  activeTab?: string | null;
  children: ReactNode;
}) {
  const [node, setNode] = useState<HTMLElement | null>(null);
  const [lead, setLead] = useState<HTMLElement | null>(null);
  const [trail, setTrail] = useState<HTMLElement | null>(null);
  const bars = useWindowEdge();

  return (
    <ShellFrame>
      <div ref={tabs || toolbar ? undefined : bars} data-shell-bar data-testid="project-bar" className={cn(BAR, barClassName)}>
        {bar}
        <ShellLinks />
      </div>
      {/* One line on a wide screen. On a phone the tab selector alone fills it,
          so the row is allowed to grow and the tools drop to a second line of
          their own rather than being squeezed into what is left — still one
          bar, so the count above holds. */}
      {(tabs || toolbar) && (
        <div
          ref={bars}
          data-shell-bar
          data-testid="tab-bar"
          className={cn(BAR, 'h-auto min-h-12 flex-wrap py-1 sm:h-12 sm:flex-nowrap sm:py-0')}
        >
          {/* Before the tabs, not inside `tab-tools`: a tab that opens a drawer
              beside the transcript wants its handle first on the row, ahead of
              Chat/Board, not mixed in with its own toolbar. */}
          <div data-testid="tab-lead" ref={setLead} className={cn(
            'flex shrink-0 items-center gap-2',
            // Reserve the toggle's hit area until the tab's portal mounts.
            activeTab === 'chat' && 'w-11',
            activeTab === 'files' && 'max-md:w-11',
          )} />
          {tabs}
          {/* `grow` off its own content width, not `flex-1` off zero: that is
              what lets the row wrap only when the tools really do not fit
              beside the tab selector. A tab with two buttons keeps the line;
              the board's eleven take the next one and scroll along it. */}
          <div
            data-testid="tab-tools"
            ref={setNode}
            className="flex min-w-0 grow items-center gap-2 sm:basis-0"
          />
          {/* Last on the row and pushed to the far edge: a control that opens
              something on the right belongs on the right, mirroring `tab-lead`
              on the left, so the two doors of the chat screen sit on the two
              sides they open (bw-81wt.29). `ml-auto` as well as the growing
              tools beside it, so it still hugs the edge on the line it lands on
              when the row wraps on a phone. */}
          <div
            data-testid="tab-trail"
            ref={setTrail}
            className="ml-auto flex shrink-0 items-center gap-2"
          />
        </div>
      )}
      <ToolSlot.Provider value={{ node, lead, trail, activeTab: activeTab ?? null }}>
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden">{children}</div>
      </ToolSlot.Provider>
    </ShellFrame>
  );
}

/**
 * A tab's own tools, drawn in the second bar.
 *
 * Written where the controls already live rather than lifted into the page that
 * draws the bar: the board's filter row alone holds eleven controls and all of
 * their state. A tab that is mounted but not showing draws nothing — the board
 * stays mounted behind the chat so its cards are not fetched twice.
 */
export function TabTools({ tab, children }: { tab: string; children: ReactNode }) {
  const { node, activeTab } = useContext(ToolSlot);
  if (!node || activeTab !== tab) return null;
  return <Portal container={node}><Toolbar>{children}</Toolbar></Portal>;
}

/**
 * A tab's own lead control, drawn ahead of the tab selector rather than after
 * it. Plain children, not a `<Toolbar>`: this slot holds one or two buttons,
 * never a row that needs its own overflow scroll. The hover labels its buttons
 * carry need nothing here: there is one `TooltipProvider`, at the root of the
 * app, and React context reaches a portal wherever it is drawn (bw-6wq6.1).
 */
export function TabLead({ tab, children }: { tab: string; children: ReactNode }) {
  const { lead, activeTab } = useContext(ToolSlot);
  if (!lead || activeTab !== tab) return null;
  return <Portal container={lead}>{children}</Portal>;
}

/**
 * A tab's own trailing control, drawn at the far right of the bar however many
 * tools the tab put before it. Same shape as `TabLead` and for the same reason:
 * the way into the panel on the right is not a tool of the tab, and a
 * reader looking for it looks at the edge it opens from (bw-81wt.29).
 */
export function TabTrail({ tab, children }: { tab: string; children: ReactNode }) {
  const { trail, activeTab } = useContext(ToolSlot);
  if (!trail || activeTab !== tab) return null;
  return <Portal container={trail}>{children}</Portal>;
}

/**
 * A row of controls. The bar around it is the chrome, so this draws none of its
 * own; what does not fit slides sideways rather than wrapping and making the
 * bar taller.
 */
export function Toolbar({ label = 'Tools', className, children }: { label?: string; className?: string; children: ReactNode }) {
  return (
    <div role="toolbar" aria-label={label} className={cn('flex min-w-0 flex-1 items-center gap-2 overflow-x-auto', className)}>
      {children}
    </div>
  );
}

/**
 * One control on a bar: an icon, with its words in the tooltip and in the
 * name a screen reader hears. A bar of sentences is a bar nobody reads, and the
 * words are still there for whoever needs them (the manager's rule on
 * descriptions, docs/designs/app-shell.md §1.4).
 */
export const ToolButton = forwardRef<
  HTMLButtonElement,
  {
    icon: ReactNode;
    label: string;
    onClick?: () => void;
    disabled?: boolean;
    /** Shown in place of the icon while the button's work is being done. */
    busy?: boolean;
    emphasis?: 'quiet' | 'loud';
    className?: string;
  } & Omit<React.ComponentProps<typeof Button>, 'children' | 'onClick' | 'disabled' | 'className'>
  // Forwards its ref because a control on this bar may be what opens a panel:
  // a panel places itself against the button it came out of, and cannot find it
  // through a component that keeps its own element to itself.
>(function ToolButton({ icon, label, onClick, disabled, busy, emphasis = 'quiet', className, ...rest }, ref) {
  return (
    <Tooltip label={label}>
      <Button
          ref={ref}
          size="sm"
          mode="icon"
          variant={emphasis === 'loud' ? 'primary' : 'ghost'}
          aria-label={label}
          disabled={disabled}
          onClick={onClick}
          // A quiet control is inked from the app's own text scale: the button's
          // ghost style names a borrowed colour that three skins paint the same
          // as the bar behind it, and dims the icon to 60% on top of that.
          className={cn(
            emphasis === 'loud'
              ? undefined
              : 'text-t-tertiary hover:bg-surface-overlay hover:text-t-primary [&_svg]:opacity-100',
            className,
          )}
          {...rest}
      >
        {busy ? <Spinner size="inherit" /> : icon}
      </Button>
    </Tooltip>
  );
});
