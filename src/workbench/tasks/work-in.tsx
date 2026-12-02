'use client';

/**
 * Where a task's work happens: a new worktree, the project folder or an
 * existing worktree. Create task's split button and the message box's chip
 * for `@task` share this menu.
 *
 * A chat in the project folder defaults to a new worktree; a chat already in
 * a worktree defaults to staying there. A pick is kept per proposal (or per
 * chat's message box), so the card and the waiting bar show the same one.
 */
import { useEffect, useState, useSyncExternalStore } from 'react';

import { ChevronDown, FolderGit2 } from 'lucide-react';

import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { tasks as tasksApi, type WorkIn, type Worktree } from '@/lib/api';
import { cn } from '@/lib/utils';
import { useUnsentLineText } from '@/workbench/drafts';

/** `new`, or the path of an existing checkout. */
type Choice = string;
const NEW = 'new';

// ── The worktrees of a chat's project ───────────────────────────────────

/** Reads in flight, so the card and the waiting bar, asking at once, share one. */
const reading = new Map<string, Promise<Worktree[]>>();

/** The worktrees of chat `sessionId`'s project; `null` until read or when they cannot be. */
export function useWorktrees(sessionId: string | null | undefined): Worktree[] | null {
  const [trees, setTrees] = useState<Worktree[] | null>(null);
  useEffect(() => {
    if (!sessionId) return;
    let live = true;
    let trees = reading.get(sessionId);
    if (!trees) {
      // Any failure, even one thrown before a promise, means no menu.
      const asked = Promise.resolve().then(() => tasksApi.worktrees(sessionId));
      trees = asked;
      reading.set(sessionId, asked);
      const done = () => { if (reading.get(sessionId) === asked) reading.delete(sessionId); };
      asked.then(done, done);
    }
    trees.then(
      (listed) => { if (live) setTrees(listed); },
      () => { if (live) setTrees(null); },
    );
    return () => { live = false; };
  }, [sessionId]);
  return trees;
}

/** The checkout chat `sessionId` works in. */
function treeOf(trees: Worktree[], sessionId: string): Worktree | undefined {
  return trees.find((tree) => tree.chats.some((chat) => chat.sessionId === sessionId));
}

// ── The pick, shared by every view of one proposal or message box ───────

const picks = new Map<string, Choice>();
const listeners = new Set<() => void>();
const pick = (key: string, choice: Choice | null) => {
  if (choice === null) picks.delete(key);
  else picks.set(key, choice);
  listeners.forEach((listener) => listener());
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};

/** Forget the pick under `key`, as after the message it was for is sent. */
export const forgetWorkIn = (key: string) => pick(key, null);

/** What each key's pick sends now, for a sender that is not a component. */
const resolved = new Map<string, WorkIn | undefined>();

/** What the pick under `key` sends, as last drawn. */
export const workInNow = (key: string): WorkIn | undefined => resolved.get(key);

export interface WorkInPlace {
  /** The worktrees, or `null` when they are not known: then there is no menu. */
  trees: Worktree[] | null;
  /** The checkout the chat is in now. */
  here: Worktree | undefined;
  choice: Choice;
  choose: (choice: Choice) => void;
  /** What to send: nothing when the work stays where the chat is. */
  workIn: WorkIn | undefined;
}

/** Where chat `sessionId`'s task will be worked on, picked under `key`. */
export function useWorkIn(key: string, sessionId: string | null | undefined): WorkInPlace {
  const trees = useWorktrees(sessionId);
  const picked = useSyncExternalStore(subscribe, () => picks.get(key), () => undefined);
  const here = trees && sessionId ? treeOf(trees, sessionId) : undefined;
  const fallback = here ? (here.isMain ? NEW : here.path) : '';
  const choice = picked !== undefined && (picked === NEW || trees?.some((tree) => tree.path === picked)) ? picked : fallback;
  const workIn: WorkIn | undefined = !here || !choice || choice === here.path
    ? undefined
    : choice === NEW ? { new: true } : { path: choice };
  const sends = workIn ? JSON.stringify(workIn) : '';
  useEffect(() => {
    resolved.set(key, sends ? JSON.parse(sends) as WorkIn : undefined);
    return () => { resolved.delete(key); };
  }, [key, sends]);
  return { trees: here ? trees : null, here, choice, choose: (next) => pick(key, next), workIn };
}

// ── Words ────────────────────────────────────────────────────────────────

/** The short name of a choice, as the chip shows it. */
export function workInLabel(place: WorkInPlace): string {
  if (place.choice === NEW) return 'New worktree';
  const tree = place.trees?.find((one) => one.path === place.choice);
  if (!tree) return 'This folder';
  return tree.isMain ? 'Project folder' : tree.name;
}

/** Where the task will start, for the line under a proposal's buttons. */
export function workInSentence(place: WorkInPlace): string {
  if (place.choice === NEW) return 'Starts in a new worktree on a task/ branch. This chat moves there.';
  const tree = place.trees?.find((one) => one.path === place.choice);
  if (!tree) return '';
  const where = tree.isMain ? 'the project folder' : tree.name;
  if (tree.path === place.here?.path) return `Starts here, in ${where}${tree.branch ? ` on ${tree.branch}` : ''}.`;
  return `Starts in ${where}. This chat moves there.`;
}

// ── The menu ─────────────────────────────────────────────────────────────

function Detail({ children }: { children: React.ReactNode }) {
  return <div className="truncate text-xs text-muted-foreground">{children}</div>;
}

function Choices({ place, align }: { place: WorkInPlace; align: 'start' | 'end' }) {
  const trees = place.trees ?? [];
  const main = trees.find((tree) => tree.isMain);
  const others = trees.filter((tree) => !tree.isMain);
  const where = (tree: Worktree) => [
    tree.branch,
    tree.path === place.here?.path ? 'This chat is here' : null,
    tree.dirty ? 'Uncommitted changes' : null,
  ].filter(Boolean).join(' · ');
  return (
    <DropdownMenuContent align={align} className="w-72 max-w-[calc(100vw-2rem)]">
      <DropdownMenuLabel>Work in</DropdownMenuLabel>
      <DropdownMenuRadioGroup value={place.choice} onValueChange={place.choose}>
        <DropdownMenuRadioItem value={NEW}>
          <div className="min-w-0">
            <div>New worktree</div>
            <Detail>{`A new task/ branch from ${main?.branch ?? 'the project folder'}`}</Detail>
          </div>
        </DropdownMenuRadioItem>
        {main && (
          <DropdownMenuRadioItem value={main.path}>
            <div className="min-w-0">
              <div>Project folder</div>
              <Detail>{where(main)}</Detail>
            </div>
          </DropdownMenuRadioItem>
        )}
        {others.length > 0 && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">Existing worktrees</DropdownMenuLabel>
            {others.map((tree) => (
              <DropdownMenuRadioItem key={tree.path} value={tree.path}>
                <div className="min-w-0">
                  <div className="truncate">{tree.name}</div>
                  <Detail>{where(tree)}</Detail>
                </div>
              </DropdownMenuRadioItem>
            ))}
          </>
        )}
      </DropdownMenuRadioGroup>
    </DropdownMenuContent>
  );
}

/** The arrow half of the Create task split button. */
export function WorkInArrow({ place, disabled }: { place: WorkInPlace; disabled?: boolean }) {
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button type="button" size="sm" mode="icon" disabled={disabled} aria-label="Where to work"><ChevronDown /></Button>
      </DropdownMenuTrigger>
      <Choices place={place} align="end" />
    </DropdownMenu>
  );
}

/** The line under a proposal card's buttons saying where the task will start. */
export function WorkInLine({ place, className }: { place: WorkInPlace; className?: string }) {
  const sentence = workInSentence(place);
  if (!place.trees || !sentence) return null;
  return (
    <p data-testid="work-in-line" className={cn('flex min-w-0 items-start gap-1.5 text-xs text-muted-foreground', className)}>
      <FolderGit2 className="mt-px size-3.5 shrink-0" />
      <span className="min-w-0 break-words">{sentence}</span>
    </p>
  );
}

/** The message box's chip while its message starts with `@task`. */
export function WorkInChip({ place }: { place: WorkInPlace }) {
  if (!place.trees) return null;
  const label = workInLabel(place);
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          radius="full"
          className="min-w-0 max-w-48 text-muted-foreground"
          aria-label={`Where to work: ${label}`}
        >
          <FolderGit2 />
          <span className="truncate">{label}</span>
          <ChevronDown />
        </Button>
      </DropdownMenuTrigger>
      <Choices place={place} align="start" />
    </DropdownMenu>
  );
}

/** A message that asks for a new task: a bare `@task` word in it. */
export const ASKS_FOR_TASK = /(^|\s)@task(?=\s|$)/;

/** The key a chat's message box keeps its pick under. */
export const composerWorkInKey = (sessionId: string) => `composer:${sessionId}`;

/** The message box's Where to work chip, shown while its message has `@task`. */
export function TaskWorkInChip({ sessionId }: { sessionId: string }) {
  const asks = ASKS_FOR_TASK.test(useUnsentLineText(sessionId));
  const place = useWorkIn(composerWorkInKey(sessionId), asks ? sessionId : null);
  if (!asks) return null;
  return <WorkInChip place={place} />;
}
