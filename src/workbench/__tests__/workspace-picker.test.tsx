/**
 * Choosing where a new chat will work (bw-ov7a.3).
 *
 * The picker offers three answers — the project, a worktree that is there, or
 * one made on the spot — and each of them has a different set of things it
 * still needs before a chat can start. What it needs is a sentence the reader
 * is shown, so it is asserted as a sentence.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi, beforeEach } from 'vitest';

import type { GitBranch, GitTree } from '@/lib/api';

const trees = vi.fn();
const branches = vi.fn();
vi.mock('@/lib/api', async (importOriginal) => ({
  ApiError: (await importOriginal<typeof import('@/lib/api')>()).ApiError,
  git: { trees: (...a: unknown[]) => trees(...a), branches: (...a: unknown[]) => branches(...a) },
}));

const {
  WorkspacePicker,
  basesAmong,
  folderName,
  suggestedBranch,
  whatIsMissing,
  worktreesAmong,
} = await import('@/workbench/workspace-picker');
type Where = Parameters<typeof whatIsMissing>[0];

function tree(name: string, extra: Partial<GitTree> = {}): GitTree {
  return {
    name,
    path: `/home/dev/app/worktrees/${name}`,
    branch: name,
    isMain: false,
    dirty: false,
    ahead: 0,
    behind: 0,
    ...extra,
  };
}

const PROJECT = tree('app', { path: '/home/dev/app', branch: 'main', isMain: true });

function branch(name: string, isRemote = false): GitBranch {
  return { name, upstream: null, ahead: 0, behind: 0, isRemote };
}

describe('what a choice still needs', () => {
  const there = [PROJECT, tree('bw-1'), tree('bw-2')];

  it('asks nothing of the project itself', () => {
    expect(whatIsMissing({ kind: 'project' }, [])).toBeNull();
  });

  it('holds an existing worktree to being one that is really there', () => {
    expect(whatIsMissing({ kind: 'existing', path: there[1].path }, there)).toBeNull();
    expect(whatIsMissing({ kind: 'existing', path: '' }, there)).toBe('Select a worktree.');
    expect(whatIsMissing({ kind: 'existing', path: '/gone' }, there)).toBe('Select a worktree.');
  });

  it('wants a name for a new worktree, and takes a separator in it as part of the name', () => {
    const half = (name: string): Where => ({ kind: 'new', name, branch: 'work', create: true, base: 'main' });
    expect(whatIsMissing(half('bw-3'), there)).toBeNull();
    // A name that follows a branch is a name, not a folder inside a folder.
    expect(whatIsMissing(half('feat/login'), there)).toBeNull();
    expect(whatIsMissing(half('../up'), there)).toBeNull();
    for (const nothing of ['', '  ', '..', '.', '/', './..']) {
      expect(whatIsMissing(half(nothing), there), nothing).toBe('Enter a worktree name.');
    }
  });

  it('makes one flat folder name out of whatever was typed', () => {
    expect(folderName('feat/login')).toBe('feat-login');
    expect(folderName('  feat / login  ')).toBe('feat-login');
    expect(folderName('a//b\\c')).toBe('a-b-c');
    expect(folderName('../up')).toBe('up');
    expect(folderName('bw-3')).toBe('bw-3');
    expect(folderName('..')).toBe('');
  });

  it('refuses a name another worktree already has, before git has to', () => {
    const same: Where = { kind: 'new', name: 'bw-1', branch: 'work', create: true, base: 'main' };
    expect(whatIsMissing(same, there)).toBe('A worktree named "bw-1" already exists.');
    // The folder is what they would collide over, so that is what is checked.
    expect(whatIsMissing({ ...same, name: 'bw/1' }, there)).toBe('A worktree named "bw-1" already exists.');
  });

  it('says which kind of branch is missing, because they are asked for differently', () => {
    const fresh: Where = { kind: 'new', name: 'bw-3', branch: '', create: true, base: 'main' };
    expect(whatIsMissing(fresh, there)).toBe('Enter a branch name.');
    expect(whatIsMissing({ ...fresh, create: false }, there)).toBe('Select a branch.');
  });

  it('lets a branch be named the way branches really are named', () => {
    const slashed: Where = { kind: 'new', name: 'bw-3', branch: 'feature/worktrees', create: true, base: 'main' };
    expect(whatIsMissing(slashed, there)).toBeNull();
    expect(whatIsMissing({ ...slashed, branch: '..' }, there)).toBe('Invalid branch name.');
    expect(suggestedBranch('  bw-3  ')).toBe('bw-3');
  });
});

describe('the lists it offers', () => {
  it('never offers the project as a worktree to send a chat to', () => {
    expect(worktreesAmong([PROJECT, tree('bw-1')]).map((t) => t.name)).toEqual(['bw-1']);
  });

  it('starts a branch only from one this copy really holds', () => {
    expect(basesAmong([branch('main'), branch('origin/main', true)]).map((b) => b.name)).toEqual(['main']);
  });
});

describe('the picker on the screen', () => {
  beforeEach(() => {
    trees.mockReset();
    branches.mockReset();
    trees.mockResolvedValue({ trees: [PROJECT, tree('bw-1')], place: '/home/dev/app/worktrees' });
    branches.mockResolvedValue({ current: 'main', branches: [branch('main'), branch('origin/main', true)] });
  });

  function draw(value: Where = { kind: 'project' }) {
    const onChange = vi.fn();
    const onMissing = vi.fn();
    render(
      <WorkspacePicker projectPath="/home/dev/app" value={value} onChange={onChange} onMissing={onMissing} />,
    );
    return { onChange, onMissing };
  }

  it('offers the project root as one of the three ways in', async () => {
    draw();
    await waitFor(() => expect(screen.getByTestId('where-project')).toHaveTextContent('Project root'));
    // The folder is the tooltip, not the label: its basename is often a name
    // the reader has never seen.
    fireEvent.pointerMove(screen.getByTestId('where-project'), { pointerType: 'mouse' });
    await waitFor(() => expect(screen.getByRole('tooltip')).toHaveTextContent('/home/dev/app'), { timeout: 2000 });
    expect(screen.getByTestId('where-existing')).toBeEnabled();
    expect(screen.getByTestId('where-new')).toBeEnabled();
  });

  it('has nothing to choose from when the project has no worktrees', async () => {
    trees.mockResolvedValue({ trees: [PROJECT], place: '/home/dev/app/worktrees' });
    draw();
    await waitFor(() => expect(screen.getByTestId('where-existing')).toBeDisabled());
    expect(
      screen.getByTestId('where-new'),
      'making the first one is exactly what this is for',
    ).toBeEnabled();
  });

  it('offers the worktree that is there when the person asks for one', async () => {
    const { onChange } = draw();
    await waitFor(() => expect(screen.getByTestId('where-existing')).toBeEnabled());
    fireEvent.click(screen.getByTestId('where-existing'));
    expect(onChange).toHaveBeenCalledWith({ kind: 'existing', path: '/home/dev/app/worktrees/bw-1' });
  });

  it('asks a new worktree for a name and a branch off the branch the project is on', async () => {
    const { onChange } = draw();
    await waitFor(() => expect(screen.getByTestId('where-new')).toBeEnabled());
    fireEvent.click(screen.getByTestId('where-new'));
    expect(onChange).toHaveBeenCalledWith({ kind: 'new', name: '', branch: '', create: true, base: 'main' });
  });

  it('lets the branch follow the name, so the ordinary case is typed once', async () => {
    const { onChange } = draw({ kind: 'new', name: '', branch: '', create: true, base: 'main' });
    await waitFor(() => expect(screen.getByTestId('where-new-name')).toBeInTheDocument());
    fireEvent.change(screen.getByTestId('where-new-name'), { target: { value: 'bw-3' } });
    expect(onChange).toHaveBeenCalledWith({ kind: 'new', name: 'bw-3', branch: 'bw-3', create: true, base: 'main' });
  });

  it('leaves a branch the person has typed alone when the name changes after it', async () => {
    const { onChange } = draw({ kind: 'new', name: 'bw', branch: 'my-own-branch', create: true, base: 'main' });
    await waitFor(() => expect(screen.getByTestId('where-new-name')).toBeInTheDocument());
    fireEvent.change(screen.getByTestId('where-new-name'), { target: { value: 'bw-3' } });
    expect(onChange).toHaveBeenCalledWith({
      kind: 'new', name: 'bw-3', branch: 'my-own-branch', create: true, base: 'main',
    });
  });

  it('swaps the branch controls for a chooser when the branch already exists', async () => {
    const { onChange } = draw({ kind: 'new', name: 'bw-3', branch: 'bw-3', create: true, base: 'main' });
    await waitFor(() => expect(screen.getByTestId('where-branch-name')).toBeInTheDocument());
    expect(screen.getByTestId('where-base')).toBeInTheDocument();
    fireEvent.click(screen.getByTestId('where-branch-existing'));
    expect(onChange).toHaveBeenCalledWith({ kind: 'new', name: 'bw-3', branch: '', create: false, base: 'main' });
  });

  it('shows the chooser and no base once that swap has been made', async () => {
    draw({ kind: 'new', name: 'bw-3', branch: '', create: false, base: 'main' });
    await waitFor(() => expect(screen.getByTestId('where-branch')).toBeInTheDocument());
    expect(screen.queryByTestId('where-branch-name')).toBeNull();
    expect(screen.queryByTestId('where-base')).toBeNull();
    expect(screen.getByTestId('where-missing')).toHaveTextContent('Select a branch.');
  });

  it('says which folder a name with a separator in it will be made in', async () => {
    draw({ kind: 'new', name: 'feat/login', branch: 'feat/login', create: true, base: 'main' });
    await waitFor(() => expect(screen.getByTestId('where-new-folder')).toHaveTextContent('Folder: feat-login'));
    expect(screen.queryByTestId('where-missing'), 'the name is taken, not refused').toBeNull();
  });

  it('says nothing about the folder when the name is already one', async () => {
    draw({ kind: 'new', name: 'bw-3', branch: 'bw-3', create: true, base: 'main' });
    await waitFor(() => expect(screen.getByTestId('where-new-name')).toBeInTheDocument());
    expect(screen.queryByTestId('where-new-folder')).toBeNull();
  });

  it('tells the button outside it what the choice still needs', async () => {
    const { onMissing } = draw({ kind: 'new', name: '', branch: '', create: true, base: 'main' });
    await waitFor(() => expect(onMissing).toHaveBeenCalledWith('Enter a worktree name.'));
  });

  it('falls back to the project, and says why, when git cannot be read', async () => {
    trees.mockRejectedValue(new Error('Could not run git'));
    draw();
    await waitFor(() =>
      expect(screen.getByTestId('where-unreadable')).toHaveTextContent('Could not run git'),
    );
    expect(screen.getByTestId('where-existing')).toBeDisabled();
  });

  it('offers no worktree choice at all when the project is not a git repository', async () => {
    const { ApiError } = await import('@/lib/api');
    trees.mockRejectedValue(
      new ApiError('API error: 422 fatal: not a git repository', 422, { notARepository: true }),
    );
    draw();
    await waitFor(() => expect(screen.queryByTestId('workspace-picker')).toBeNull());
    expect(screen.queryByTestId('where-unreadable')).toBeNull();
  });
});
