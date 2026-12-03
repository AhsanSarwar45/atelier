/**
 * A file the diff left out loads when the reader asks for it.
 *
 * The server lists every untracked file but reads only a bounded amount of
 * them: a file over its size limit, and every file past its total, comes back
 * with `omitted` set and no lines. The section says why and offers to load
 * it; loading asks the server for that one file by name and draws its lines.
 */
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { GitDiffFile } from '@/lib/api';
import { GitDiffView } from '@/workbench/git-diff-view';
import { PathsOpenProvider } from '@/workbench/open-path';

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: vi.fn() }),
  useSearchParams: () => new URLSearchParams('id=p1&tab=chat'),
}));

const calls = vi.hoisted(() => ({
  diff: vi.fn(),
  diffFile: vi.fn(),
  watch: vi.fn(),
  trees: vi.fn(),
}));

vi.mock('@/lib/api', async (whatItReallyIs) => ({
  ...(await whatItReallyIs<Record<string, unknown>>()),
  git: calls,
}));

const REPO = '/tmp/a-worktree';

function skipped(path: string, omitted: 'large' | 'many', bytes: number): GitDiffFile {
  return {
    path,
    oldPath: null,
    status: 'untracked',
    additions: 0,
    deletions: 0,
    binary: false,
    hunks: [],
    omitted,
    bytes,
  };
}

function loaded(path: string): GitDiffFile {
  return {
    path,
    oldPath: null,
    status: 'untracked',
    additions: 2,
    deletions: 0,
    binary: false,
    hunks: [
      {
        oldStart: 0,
        oldLines: 0,
        newStart: 1,
        newLines: 2,
        lines: [
          { kind: 'added', text: 'first loaded line' },
          { kind: 'added', text: 'second loaded line' },
        ],
      },
    ],
  };
}

function section(path: string) {
  const found = screen.getAllByTestId('git-diff-file').find((one) => one.getAttribute('data-path') === path);
  if (!found) throw new Error(`no section drawn for ${path}`);
  return found;
}

describe('a file the diff left out', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    calls.watch.mockReturnValue(() => {});
    calls.trees.mockResolvedValue({
      trees: [{ name: 'a-worktree', path: REPO, branch: 'main', isMain: true, dirty: false, ahead: 0, behind: 0 }],
      place: REPO,
    });
  });

  it('says why it was left out', async () => {
    calls.diff.mockResolvedValue({
      files: [skipped('big.log', 'large', 3 * 1024 * 1024), skipped('out/9.txt', 'many', 20)],
    });
    render(
      <PathsOpenProvider projectPath={REPO}>
        <GitDiffView path={REPO} />
      </PathsOpenProvider>,
    );

    await waitFor(() => expect(screen.getAllByTestId('git-diff-file')).toHaveLength(2));
    expect(within(section('big.log')).getByTestId('git-diff-omitted')).toHaveTextContent('3.0 MB');
    expect(within(section('out/9.txt')).getByTestId('git-diff-omitted')).toHaveTextContent(/untracked files/i);
  });

  it('loads that one file by name and draws its lines', async () => {
    calls.diff.mockResolvedValue({ files: [skipped('big.log', 'large', 3 * 1024 * 1024)] });
    calls.diffFile.mockResolvedValue({ files: [loaded('big.log')] });
    render(
      <PathsOpenProvider projectPath={REPO}>
        <GitDiffView path={REPO} />
      </PathsOpenProvider>,
    );

    const load = await screen.findByRole('button', { name: /load/i });
    fireEvent.click(load);

    await waitFor(() => expect(section('big.log')).toHaveTextContent('second loaded line'));
    expect(calls.diffFile).toHaveBeenCalledWith(REPO, 'big.log', undefined);
    expect(within(section('big.log')).queryByTestId('git-diff-omitted')).toBeNull();
  });
});
