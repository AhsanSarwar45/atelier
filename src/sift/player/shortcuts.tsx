/** What the keys do on the page of a video. */
'use client';

import { useEffect } from 'react';

import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import type { Chapter } from '@/sift/api';
import type { Player } from '@/sift/player/player';

interface Listed {
  /** As the list names the keys. */
  shown: string;
  label: string;
}

export interface Shortcut extends Listed {
  /** As the browser names them, with `Shift+` before a letter or an arrow. */
  keys: string[];
  act: (key: string) => void;
  /** Does it again while the key is held. */
  repeats?: boolean;
}

/** What the page around the player does. */
export interface Around {
  captions: () => void;
  voice: () => void;
  quality: () => void;
  full: () => void;
  theater: () => void;
  next: () => void;
  save: () => void;
  help: () => void;
}

/** Further into a section than this, the key for the one before goes to its start. */
const INTO = 3;

export function toChapter(player: Player, chapters: Chapter[], way: -1 | 1): void {
  const at = player.at();
  const starts = chapters.map((chapter) => chapter.at);
  const to = way > 0 ? starts.find((start) => start > at + 0.5) : (starts.filter((start) => start < at - INTO).at(-1) ?? 0);
  if (to !== undefined) player.seek(to);
}

export const shortcutsOf = (player: Player, chapters: Chapter[], around: Around): Shortcut[] => {
  const speed = (by: number) => {
    player.setSpeed(player.state().speed + by);
    player.say(`${player.state().speed}×`);
  };
  const volume = (by: number) => {
    player.setVolume(player.state().volume + by);
    player.say(`Volume ${Math.round(player.state().volume * 100)}%`);
  };
  return [
    { keys: [' ', 'k'], shown: 'Space or K', label: 'Play or pause', act: player.toggle },
    { keys: ['j', 'l'], shown: 'J or L', label: 'Back or forward 10 seconds', repeats: true, act: (key) => player.skip(key === 'j' ? -10 : 10) },
    { keys: ['ArrowLeft', 'ArrowRight'], shown: '← or →', label: 'Back or forward 5 seconds', repeats: true, act: (key) => player.skip(key === 'ArrowLeft' ? -5 : 5) },
    { keys: ['Shift+ArrowLeft', 'Shift+ArrowRight'], shown: 'Shift + ← or →', label: 'Previous or next section', act: (key) => toChapter(player, chapters, key.endsWith('Left') ? -1 : 1) },
    { keys: Array.from('0123456789'), shown: '0 to 9', label: 'Go to 0% to 90%', act: (key) => player.seek((player.state().total * Number(key)) / 10) },
    { keys: ['Home', 'End'], shown: 'Home or End', label: 'Start or end', act: (key) => player.seek(key === 'Home' ? 0 : player.state().total) },
    { keys: [',', '.'], shown: ', or .', label: 'Previous or next frame while paused', repeats: true, act: (key) => player.step(key === ',' ? -1 : 1) },
    { keys: ['<', '>'], shown: '< or >', label: 'Slower or faster', repeats: true, act: (key) => speed(key === '<' ? -0.25 : 0.25) },
    { keys: ['Backspace'], shown: 'Backspace', label: 'Normal speed and back', act: () => { player.toggleSpeed(); speed(0); } },
    { keys: ['ArrowUp', 'ArrowDown'], shown: '↑ or ↓', label: 'Volume', repeats: true, act: (key) => volume(key === 'ArrowUp' ? 0.05 : -0.05) },
    { keys: ['m'], shown: 'M', label: 'Mute', act: player.toggleMuted },
    { keys: ['c'], shown: 'C', label: 'Captions', act: around.captions },
    { keys: ['v'], shown: 'V', label: 'English or original audio', act: around.voice },
    { keys: ['q'], shown: 'Q', label: 'Quality', act: around.quality },
    { keys: ['Enter'], shown: 'Enter', label: 'Skip segment or undo', act: player.actOnSegment },
    { keys: ['f'], shown: 'F', label: 'Full screen', act: around.full },
    { keys: ['t'], shown: 'T', label: 'Theater', act: around.theater },
    { keys: ['i'], shown: 'I', label: 'Picture-in-picture', act: player.float },
    { keys: ['Shift+n'], shown: 'Shift + N', label: 'Next video', act: around.next },
    { keys: ['s'], shown: 'S', label: 'Save', act: around.save },
    { keys: ['?'], shown: '?', label: 'Keyboard shortcuts', act: around.help },
  ];
};

const nameOf = ({ key, shiftKey }: KeyboardEvent): string => {
  const letter = key.length === 1 && key.toLowerCase() !== key.toUpperCase();
  // Shift is part of typing a sign such as "?".
  return `${shiftKey && (letter || key.length > 1) ? 'Shift+' : ''}${letter ? key.toLowerCase() : key}`;
};

/** Where keys have a meaning of their own. */
const TYPING = 'input:not([type=range]):not([type=checkbox]):not([type=radio]), textarea, select, [contenteditable]:not([contenteditable=false]), [role=dialog], [role=menu], [role=listbox]';
const PRESSED = 'button, a[href], summary, [role=button], [role=menuitem], [role=tab], [role=radio], [role=switch], input';

/** Does what the keys ask for. `escape` says whether it used the key. */
export function useShortcuts(shortcuts: Shortcut[], escape: () => boolean): void {
  const onKeyDown = useSteadyCallback((event: KeyboardEvent) => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
    const target = event.target instanceof Element ? event.target : document.body;
    if (target.closest(TYPING)) return;
    if (event.key === 'Escape') {
      if (escape()) event.preventDefault();
      return;
    }
    const name = nameOf(event);
    if ((name === ' ' || name === 'Enter') && target.closest(PRESSED)) return;
    if (target.matches('input[type=range]') && /^(Arrow|Home|End|Page)/.test(name)) return;
    const shortcut = shortcuts.find((one) => one.keys.includes(name));
    if (!shortcut || (event.repeat && !shortcut.repeats)) return;
    event.preventDefault();
    shortcut.act(name);
  });
  useEffect(() => {
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onKeyDown]);
}

/** The search box listens for its key itself, on every page of Sift. */
const SEARCH: Listed = { shown: '/', label: 'Search' };

export function ShortcutList({ shortcuts, open, onOpenChange }: { shortcuts: Shortcut[]; open: boolean; onOpenChange: (open: boolean) => void }) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-2xl">
        <DialogHeader>
          <DialogTitle>Keyboard shortcuts</DialogTitle>
          <DialogDescription className="sr-only">What each key does on this page</DialogDescription>
        </DialogHeader>
        <dl className="grid gap-x-8 gap-y-2 text-sm sm:grid-cols-2">
          {[...shortcuts, SEARCH].map(({ shown, label }) => (
            <div key={shown} className="flex items-baseline justify-between gap-4">
              <dt className="text-t-secondary">{label}</dt>
              <dd className="shrink-0">
                <kbd className="font-mono text-xs text-t-primary">{shown}</kbd>
              </dd>
            </div>
          ))}
        </dl>
      </DialogContent>
    </Dialog>
  );
}
