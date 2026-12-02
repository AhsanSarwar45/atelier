'use client';

/**
 * Where a new chat will work (bw-ov7a.3).
 *
 * A chat could only ever be started in the project's own root, so somebody
 * whose work happens in worktrees had to make the worktree in a terminal, and
 * then had no way to tell the app about it: the chat opened in the project and
 * every chip in the app went on naming the project. This is the choice itself
 * — the project, one of its worktrees, or a new worktree named here — and it
 * is the only place in the app that offers to make one.
 *
 * The decisions are separated from the drawing on purpose. What makes a choice
 * unstartable is a sentence the reader has to be shown, and it is the same
 * sentence the server would refuse with, so it is stated once and proved
 * without a screen.
 */

import { useEffect, useState } from 'react';

import { FolderGit2, GitBranch, Plus } from 'lucide-react';

import { Input } from '@/components/ui/input';
import { Picker } from '@/components/ui/picker';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { Tooltip } from '@/components/ui/tooltip';
import type { GitBranch as Branch, GitTree } from '@/lib/api';
import * as api from '@/lib/api';
import { SectionHeading } from '@/workbench/section-heading';

/** The place a chat is to be started in, as the person has said it so far. */
export type Where =
  /** The project's own checkout, which is where every chat used to go. */
  | { kind: 'project' }
  /** A worktree that is already there, by the path git gave for it. */
  | { kind: 'existing'; path: string }
  /**
   * A worktree to be made first. `create` is whether the branch is a new one:
   * with it, `base` says where that branch starts, and without it `branch` is
   * a branch that already exists.
   */
  | { kind: 'new'; name: string; branch: string; create: boolean; base: string };

/**
 * The folder a typed name is made in — the same rule the server holds the
 * name to, said here so the reader sees the answer while they type.
 *
 * What a person types here is a name, not a path. Branches are named
 * `feat/login` all day, and the name a worktree is given usually follows the
 * branch, so a slash in the box means the word "feat/login", never a folder
 * called `feat` with a folder inside it. The separators become hyphens and
 * the worktrees stay side by side in one flat place. `.` and `..` name
 * nothing, so they fall out rather than climbing anywhere.
 */
export function folderName(name: string): string {
  return name
    .split(/[\\/]+/)
    .map((part) => part.trim())
    .filter((part) => part && part !== '.' && part !== '..')
    .join('-');
}

/** Whether a branch name is one git would take. */
export function isBranchName(name: string): boolean {
  const trimmed = name.trim();
  if (!trimmed || trimmed.includes('\\')) return false;
  return trimmed.split('/').every((part) => part && part !== '.' && part !== '..');
}

/**
 * What stops this choice from being started, in words for the reader — and
 * `null` when nothing does.
 */
export function whatIsMissing(where: Where, trees: GitTree[]): string | null {
  if (where.kind === 'project') return null;
  if (where.kind === 'existing') {
    return trees.some((tree) => tree.path === where.path) ? null : 'Select a worktree.';
  }
  // The folder is what one worktree can collide with another over, so it is
  // the folder that must be unused, not the text as it was typed.
  const folder = folderName(where.name);
  if (!folder) return 'Enter a worktree name.';
  if (trees.some((tree) => tree.name === folder)) {
    return `A worktree named "${folder}" already exists.`;
  }
  if (!where.branch.trim()) return where.create ? 'Enter a branch name.' : 'Select a branch.';
  if (where.create && !isBranchName(where.branch)) {
    return 'Invalid branch name.';
  }
  return null;
}

/**
 * The branch a new worktree gets when the person has not said otherwise: the
 * worktree's own name, which is how a worktree per piece of work is kept
 * straight — and it is only a suggestion, replaced the moment they type.
 */
export function suggestedBranch(name: string): string {
  return name.trim();
}

/** Whether a read was refused because the project folder has no repository. */
function isNotARepository(reason: unknown): boolean {
  return (
    reason instanceof api.ApiError
    && (reason.body as { notARepository?: boolean } | undefined)?.notARepository === true
  );
}

/** The worktrees a person can send a chat to: everything but the project. */
export function worktreesAmong(trees: GitTree[]): GitTree[] {
  return trees.filter((tree) => !tree.isMain);
}

/** The lines of work a new branch can start from, newest listing first. */
export function basesAmong(branches: Branch[]): Branch[] {
  return branches.filter((branch) => !branch.isRemote);
}

export function WorkspacePicker({
  projectPath,
  value,
  onChange,
  onMissing,
  disabled,
}: {
  projectPath: string;
  value: Where;
  onChange: (where: Where) => void;
  /**
   * What the choice still needs, whenever that changes — the button that
   * starts the chat lives outside this box and cannot ask git what worktrees
   * are there.
   */
  onMissing?: (missing: string | null) => void;
  disabled?: boolean;
}) {
  const [trees, setTrees] = useState<GitTree[]>([]);
  const [branches, setBranches] = useState<Branch[]>([]);
  const [current, setCurrent] = useState<string>('');
  /** Why the choices below are only "the project", when that is why. */
  const [unreadable, setUnreadable] = useState<string | null>(null);
  /**
   * The project is a plain folder. Worktrees are a git idea, so there is
   * nothing to choose and nothing to explain: the chat runs in the folder.
   */
  const [noRepository, setNoRepository] = useState(false);

  useEffect(() => {
    const stop = new AbortController();
    let live = true;
    Promise.all([
      api.git.trees(projectPath, stop.signal),
      api.git.branches(projectPath, stop.signal),
    ])
      .then(([checkouts, lines]) => {
        if (!live) return;
        setTrees(checkouts.trees);
        setBranches(lines.branches);
        setCurrent(lines.current);
        setUnreadable(null);
        setNoRepository(false);
      })
      .catch((reason: unknown) => {
        if (!live || stop.signal.aborted) return;
        if (isNotARepository(reason)) {
          setNoRepository(true);
          setUnreadable(null);
          return;
        }
        setNoRepository(false);
        setUnreadable(reason instanceof Error ? reason.message : String(reason));
      });
    return () => {
      live = false;
      stop.abort();
    };
  }, [projectPath]);

  const project = trees.find((tree) => tree.isMain) ?? null;
  const worktrees = worktreesAmong(trees);
  const bases = basesAmong(branches);
  const missing = whatIsMissing(value, trees);
  useEffect(() => {
    onMissing?.(missing);
  }, [missing, onMissing]);

  // The three ways in. A project with no worktrees yet still offers to make
  // one — that is the whole point — but there is nothing to choose from.
  const modes = [
    {
      kind: 'project' as const,
      // Not "Main", which reads as the main branch when the control beneath it
      // is about branches. This is the folder the project was added as, and
      // the folder itself is the tooltip: a project checked out as
      // `.workbench-run-…` or `app` tells the reader nothing as a label, and
      // truncated it tells them less.
      label: 'Project root',
      title: project?.path ?? projectPath,
      icon: <FolderGit2 className="size-3.5" />,
    },
    { kind: 'existing' as const, label: 'Existing', title: 'Use an existing worktree', icon: <GitBranch className="size-3.5" /> },
    { kind: 'new' as const, label: 'New', title: 'Create a new worktree', icon: <Plus className="size-3.5" /> },
  ];

  function pick(kind: Where['kind']) {
    if (kind === value.kind) return;
    if (kind === 'project') onChange({ kind: 'project' });
    if (kind === 'existing') onChange({ kind: 'existing', path: worktrees[0]?.path ?? '' });
    if (kind === 'new') {
      onChange({ kind: 'new', name: '', branch: '', create: true, base: current || 'HEAD' });
    }
  }

  if (noRepository) return null;

  return (
    <section className="flex flex-col gap-2" data-testid="workspace-picker">
      <SectionHeading>Worktree</SectionHeading>
      <ToggleGroup
        type="single"
        variant="outline"
        size="md"
        className="grid grid-cols-3 gap-2"
        aria-label="Worktree"
        value={value.kind}
        onValueChange={(kind) => pick(kind as Where['kind'])}
      >
        {modes.map((mode) => (
          <Tooltip key={mode.kind} label={mode.title} wrapperClassName="w-full">
            <ToggleGroupItem
              value={mode.kind}
              disabled={disabled || (mode.kind === 'existing' && worktrees.length === 0)}
              data-testid={`where-${mode.kind}`}
              className="w-full"
            >
              {mode.icon}
              <span className="truncate">{mode.label}</span>
            </ToggleGroupItem>
          </Tooltip>
        ))}
      </ToggleGroup>

      {value.kind === 'existing' && (
        <Picker
          label="Worktree"
          data-testid="where-worktree"
          placeholder="Select a worktree"
          searchPlaceholder="Search worktrees"
          empty="No worktree matches"
          value={value.path}
          onChange={(path) => onChange({ kind: 'existing', path })}
          disabled={disabled}
          choices={worktrees.map((tree) => ({
            value: tree.path,
            label: tree.name,
            hint: `${tree.branch ?? 'detached'}${tree.dirty ? ' — modified' : ''}`,
            // The path is not shown — two worktrees can share a name only by
            // living in different folders, and that is what tells them apart.
            keywords: tree.path,
          }))}
        />
      )}

      {value.kind === 'new' && (
        <div className="flex flex-col gap-2">
          <Input
            aria-label="Worktree name"
            placeholder="Worktree name"
            value={value.name}
            disabled={disabled}
            data-testid="where-new-name"
            // The branch follows the name until the person says otherwise, so
            // the ordinary case — one worktree, one branch, one name — is
            // typed once rather than twice.
            onChange={(event) => {
              const name = event.target.value;
              const followed = value.create && value.branch === suggestedBranch(value.name);
              onChange({
                ...value,
                name,
                branch: followed ? suggestedBranch(name) : value.branch,
              });
            }}
          />
          {/* A name with a separator in it is taken as a name, and this is
              the folder it lands in — said only when it differs from what
              they typed, so the ordinary name gets no remark. */}
          {folderName(value.name) && folderName(value.name) !== value.name.trim() && (
            <p className="text-xs text-muted-foreground" data-testid="where-new-folder">
              Folder: {folderName(value.name)}
            </p>
          )}
          <ToggleGroup
            type="single"
            variant="outline"
            size="md"
            className="gap-2"
            aria-label="Branch"
            value={value.create ? 'new' : 'existing'}
            onValueChange={(which) =>
              onChange(
                which === 'new'
                  ? { ...value, create: true, branch: suggestedBranch(value.name) }
                  : { ...value, create: false, branch: '' },
              )
            }
          >
            <ToggleGroupItem value="new" disabled={disabled} data-testid="where-branch-new">
              New branch
            </ToggleGroupItem>
            <ToggleGroupItem
              value="existing"
              disabled={disabled || bases.length === 0}
              data-testid="where-branch-existing"
            >
              Existing branch
            </ToggleGroupItem>
          </ToggleGroup>
          {value.create ? (
            <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
              <Input
                aria-label="Branch name"
                placeholder="Branch name"
                value={value.branch}
                disabled={disabled}
                data-testid="where-branch-name"
                onChange={(event) => onChange({ ...value, branch: event.target.value })}
              />
              <span className="shrink-0 text-xs text-muted-foreground">Base</span>
              <Picker
                label="Base branch"
                data-testid="where-base"
                className="sm:w-48"
                placeholder="Base branch"
                searchPlaceholder="Search branches"
                empty="No branch matches"
                value={value.base}
                onChange={(base) => onChange({ ...value, base })}
                disabled={disabled}
                choices={bases.map((branch) => ({ value: branch.name, label: branch.name }))}
              />
            </div>
          ) : (
            <Picker
              label="Branch"
              data-testid="where-branch"
              placeholder="Select a branch"
              searchPlaceholder="Search branches"
              empty="No branch matches"
              value={value.branch}
              onChange={(branch) => onChange({ ...value, branch })}
              disabled={disabled}
              choices={bases.map((branch) => ({ value: branch.name, label: branch.name }))}
            />
          )}
        </div>
      )}

      {/* What the choice still needs, said where it is being made rather than
          after the button has been pressed. */}
      {missing && value.kind !== 'project' && (
        <p className="text-xs text-muted-foreground" data-testid="where-missing">
          {missing}
        </p>
      )}
      {unreadable && (
        <p className="text-xs text-muted-foreground" data-testid="where-unreadable">
          Could not read worktrees, so this chat will run in the main checkout: {unreadable}
        </p>
      )}
    </section>
  );
}
