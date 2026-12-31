'use client';

/**
 * The strip of open files above the viewer (bw-g3o3.14).
 *
 * It draws what `open-files.ts` decides: a tab per open file, the one being
 * read lit, and the preview slot in italics so a reader can see at a glance
 * that their next click will take it away. The ways out are the ones every
 * editor has — the ×, a middle click, and Ctrl+W for the one in front.
 *
 * The dirty dot is the seam for editing (bw-g3o3.8): hand `dirty` the paths
 * with unsaved changes and the tab wears a dot in place of its ×, and call
 * `onPin` on the first keystroke so an edited file cannot be replaced out of
 * the preview slot mid-sentence. Nothing here reads or writes a file itself.
 */

import { useEffect, useRef } from 'react';

import { FileDiff, GitCommitHorizontal } from 'lucide-react';

import { FILE_KINDS, fileKind } from '@/components/file-kinds';
import { BadgeDot } from '@/components/ui/badge';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip } from '@/components/ui/tooltip';
import { reveal, useListMotion, useMotionChange } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { diffTabOf, type OpenFiles } from '@/workbench/open-files';

/**
 * The kind's own ink, pulled out of the badge classes so a tab, a badge and a
 * tree row all colour the same extension the same way. The badge string is
 * border + background + text together; only the text half belongs on an icon.
 */
function inkFor(path: string): string {
  const classes = FILE_KINDS[fileKind(path)].color.split(' ');
  return classes.find((one) => one.startsWith('text-')) ?? 'text-t-muted';
}

/** What a tab is called: the file's own name, not the path that led to it. */
export function tabName(path: string): string {
  const diff = diffTabOf(path);
  if (diff) return diff.commit ? diff.commit.slice(0, 7) : 'Changes';
  const parts = path.split('/').filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export interface OpenFilesStripProps {
  state: OpenFiles;
  /** A single click: show it, taking the preview slot if it is new. */
  onPreview: (path: string) => void;
  /** A double click: keep it. */
  onPin: (path: string) => void;
  onMove?: (from: string, to: string) => void;
  /** The ×, or a middle click. */
  onClose: (path: string) => void;
  /** Ctrl+W. */
  onCloseCurrent: () => void;
  /** Open files with unsaved edits, filled by bw-g3o3.8. */
  dirty?: ReadonlySet<string>;
  className?: string;
}

export function OpenFilesStrip({
  state,
  onPreview,
  onPin,
  onMove,
  onClose,
  onCloseCurrent,
  dirty,
  className,
}: OpenFilesStripProps) {
  const list = useRef<HTMLDivElement>(null);
  const dragging = useRef<string | null>(null);
  const moveTabs = useListMotion(list, 'data-tab-value');
  const move = (from: string, to: string) => {
    if (!onMove || from === to) return;
    moveTabs('move-tab');
    onMove(from, to);
  };
  useMotionChange('files', state.current, (previous) => {
    // Closing the current file already animates the surviving tabs.
    if (previous && !state.files.some(file => file.path === previous)) return;
    const current = list.current?.querySelector('[data-current]');
    reveal(current?.closest('[data-slot="tab"]'), 'open-file', -12, 0);
  });
  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key.toLowerCase() !== 'w' || !(event.ctrlKey || event.metaKey) || event.altKey) return;
      // A browser keeps Ctrl+W for its own tab and will not always give it up,
      // so this is asked for rather than assumed. Where the app owns the key —
      // a desktop window — it closes the file, which is what a reader means.
      event.preventDefault();
      moveTabs('close-tab');
      onCloseCurrent();
    };
    window.addEventListener('keydown', close);
    return () => window.removeEventListener('keydown', close);
  }, [moveTabs, onCloseCurrent]);

  if (state.files.length === 0) return null;

  return (
    // Chosen with the mouse or with Enter and Space, as before; the arrow keys
    // only walk along the strip, so passing a file on the way to another does
    // not open it.
    <Tabs value={state.current ?? ''} onValueChange={onPreview} activationMode="manual">
      <TabsList
        variant="strip"
        ref={list}
        data-testid="open-files-strip"
        aria-label="Open files"
        className={cn('isolate', className)}
      >
        {state.files.map((file) => {
          const current = file.path === state.current;
          const unsaved = dirty?.has(file.path) === true;
          const diff = diffTabOf(file.path);
          const Icon = diff ? (diff.commit ? GitCommitHorizontal : FileDiff) : FILE_KINDS[fileKind(file.path)].icon;
          const label = diff ? (diff.commit ? `Commit ${diff.commit.slice(0, 7)}` : 'Uncommitted changes') : file.path;
          return (
            // The whole path on hover: a strip full of `index.ts` is otherwise
            // several files with one name.
            <Tooltip key={file.path} label={label} side="bottom">
              <TabsTrigger
                value={file.path}
                // Keep the moving tab opaque above the label it crosses.
                containerClassName={current ? 'z-10' : 'focus-within:z-20 focus-within:bg-surface-base'}
                data-testid="open-file"
                data-path={file.path}
                draggable={Boolean(onMove)}
                aria-keyshortcuts={onMove ? 'Alt+Shift+ArrowLeft Alt+Shift+ArrowRight' : undefined}
                onKeyDown={(event) => {
                  if (!event.altKey || !event.shiftKey || !onMove) return;
                  const step = event.key === 'ArrowLeft' ? -1 : event.key === 'ArrowRight' ? 1 : 0;
                  if (!step) return;
                  event.preventDefault();
                  event.stopPropagation();
                  const target = state.files[state.files.indexOf(file) + step];
                  if (target) move(file.path, target.path);
                }}
                onDragStart={(event) => {
                  dragging.current = file.path;
                  event.dataTransfer.effectAllowed = 'move';
                  event.dataTransfer.setData('application/x-atelier-tab', file.path);
                }}
                onDragOver={(event) => {
                  if (dragging.current) event.preventDefault();
                }}
                onDrop={(event) => {
                  if (!dragging.current) return;
                  event.preventDefault();
                  move(dragging.current, file.path);
                  dragging.current = null;
                }}
                onDragEnd={() => { dragging.current = null; }}
                data-diff={diff ? (diff.commit ?? 'working') : undefined}
                data-preview={file.preview || undefined}
                data-current={current || undefined}
                data-dirty={unsaved || undefined}
                onDoubleClick={() => onPin(file.path)}
                onClose={() => {
                  moveTabs('close-tab');
                  onClose(file.path);
                }}
                closeLabel={`Close ${tabName(file.path)}`}
                closeTestId="open-file-close"
                closeMark={
                  unsaved ? (
                    <BadgeDot
                      solid
                      data-testid="open-file-dirty"
                      aria-label="Unsaved changes"
                      className="mr-1.5 text-t-secondary"
                    />
                  ) : undefined
                }
              >
                <Icon className={diff ? 'text-sky-400' : inkFor(file.path)} />
                <span className={cn('truncate', file.preview && 'italic')}>{tabName(file.path)}</span>
              </TabsTrigger>
            </Tooltip>
          );
        })}
      </TabsList>
    </Tabs>
  );
}
