/**
 * One `git status` per repository, however many things are drawn from it
 * (bw-o5i3.4).
 *
 * Two parts of the Files tab are drawn from the same answer: the tree, which
 * colours a name by what git says about it, and the Git rail beside it. Each
 * asked for itself. Both are kept current by the same rule — the watch on the
 * git directory, plus a slow look every five seconds for an edit no watcher
 * can see (`use-repository-reads.ts`) — so the two ran their own `git status`
 * on the same repository a few milliseconds apart, twice every five seconds,
 * for as long as the tab was open.
 *
 * Running git is not usually the expensive part. What makes this worth
 * caching is the size of the result: `--untracked-files=all` lists every
 * untracked path one by one, and on a checkout whose `.gitignore` does not
 * cover its virtualenv and its build output that is 5,099 paths and 318 KB of
 * JSON, parsed and turned into a map twice.
 *
 * So a result is cached briefly and the second caller gets the first caller's
 * result. The cache only serves the periodic poll, which has no reason to
 * expect a change. The two reads that DO have a reason invalidate the cache
 * first:
 *
 * - A user action (a refresh, a stage, a commit) requests a fresh result,
 *   because the point of reading again after a write is to see the write.
 * - A reason to think it changed: the watcher reporting a change in the git
 *   directory, or the window regaining focus after the user was in a terminal.
 *   `use-repository-reads.ts` says so here before it tells its caller to read,
 *   and because every reader of one repository says it before any of them
 *   reads, they still share the single run that follows.
 */
'use client';

import { git, type GitStatus } from '@/lib/api';

/**
 * How long an answer stands in for the next asker's, in ms.
 *
 * Under half the slow look's five seconds, so the two readers of one
 * repository share an answer however their intervals happen to line up, and
 * short enough that nothing on screen is ever a whole cycle behind.
 */
export const FRESHLY_READ_MS = 2_000;

/** The cached result for a repository, and when it was fetched. */
const cache = new Map<string, { at: number; status: GitStatus }>();

/** The read already on its way for a repository, so a second asker joins it. */
const onTheWay = new Map<string, Promise<GitStatus>>();

/**
 * How many times a repository has been said to have moved, which is what makes
 * an answer keepable or not.
 *
 * A run started before the news is not the answer to the news, however long
 * after it the run happens to finish. Without this, a burst — a push writing a
 * handful of refs, a commit writing several files — would end with the run it
 * started cached as current, and every caller would then be shown a repository
 * as it was a moment before the burst until the cache entry expired.
 */
const moves = new Map<string, number>();

/**
 * Repositories whose next read is owed a new run of git by the server.
 *
 * The server holds an answer for a few seconds and gives it to every window
 * that asks, which is what makes any number of windows cost what one does. A
 * reader coming back to the window has been away, possibly editing the very
 * files this is about, so the one read that follows asks the server to run
 * git rather than hand over what it gave another window a moment ago.
 */
const owedFresh = new Set<string>();

/**
 * What git says about `path`, possibly the answer it just gave somebody else.
 *
 * `fresh` is for a read the user asked for: it ignores the cache and
 * replaces it. A quiet read — the slow look, or a watcher firing — does not
 * need to be the one that runs git.
 *
 * The caller's abort signal is deliberately not passed down: the answer is
 * shared, and one caller going away must not take another caller's read with
 * it. Callers check their own signal when the answer arrives, which is what
 * they did before; all that is lost is the cancelling of a request that a
 * local repository answers in milliseconds.
 */
export async function readRepositoryStatus(
  path: string,
  { fresh = false }: { fresh?: boolean } = {},
): Promise<GitStatus> {
  if (!fresh) {
    const last = cache.get(path);
    if (last && Date.now() - last.at < FRESHLY_READ_MS) return last.status;
    const already = onTheWay.get(path);
    if (already) return already;
  }
  const movesBefore = moves.get(path) ?? 0;
  const anew = owedFresh.delete(path) || fresh;
  const reading = (anew ? git.status(path, undefined, true) : git.status(path))
    .then((status) => {
      // Kept only if nothing said the repository moved while this was running.
      // The caller is still given it — it is the newest answer anyone has —
      // but the next asker runs git rather than being handed it.
      if ((moves.get(path) ?? 0) === movesBefore) cache.set(path, { at: Date.now(), status });
      return status;
    })
    .finally(() => {
      if (onTheWay.get(path) === reading) onTheWay.delete(path);
    });
  onTheWay.set(path, reading);
  return reading;
}

/**
 * The repository changed, so the cached status is no longer valid.
 *
 * Only the cached result is removed: a read already on its way was started for this
 * same news, and the reader behind it should join that one rather than start a
 * second run over the same repository.
 */
export function repositoryMayHaveMoved(path: string, { askAnew = false }: { askAnew?: boolean } = {}): void {
  cache.delete(path);
  moves.set(path, (moves.get(path) ?? 0) + 1);
  if (askAnew) owedFresh.add(path);
}

/** Clear the whole cache. For tests that need a clean state. */
export function forgetRepositoryStatus(): void {
  cache.clear();
  onTheWay.clear();
  moves.clear();
  owedFresh.clear();
}
