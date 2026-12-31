import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';

import { GitBranch, GitCommitHorizontal } from 'lucide-react';

import type { Mentions } from '@/components/markdown-body';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import { toast } from '@/hooks/use-toast';
import { git } from '@/lib/api';
import { cn } from '@/lib/utils';
import { COMMIT_ID } from '@/workbench/commit-query';

type Target = { kind: 'commit'; sha: string } | { kind: 'branch'; ref: string };

// Only mounted messages ask Git. Share the branch list and each prefix lookup
// across rows, including when a row scrolls out of the transcript and back.
function repository(path: string) {
  let branches: Promise<Map<string, string>> | undefined;
  const commits = new Map<string, Promise<Target | null>>();
  return {
    path,
    invalidate() {
      branches = undefined;
      commits.clear();
    },
    async resolve(name: string): Promise<Target | null> {
      if (COMMIT_ID.test(name)) {
        const sha = name.toLowerCase();
        let result = commits.get(sha);
        if (!result) {
          result = git.log(path, { sha, limit: 1 }).then(({ commits }) => {
            // The log can return HEAD even when the requested ID is unknown.
            const full = commits[0]?.sha;
            return full?.startsWith(sha) ? { kind: 'commit', sha: full } : null;
          });
          commits.set(sha, result);
        }
        const commit = await result;
        if (commit) return commit;
      }
      branches ??= git.branches(path).then(({ branches }) => new Map(
        branches.map(({ name, isRemote }) => [name, (isRemote ? 'refs/remotes/' : 'refs/heads/') + name]),
      ));
      const ref = (await branches).get(name);
      return ref ? { kind: 'branch', ref } : null;
    },
  };
}

function GitMention({ repo, name, original, open }: {
  repo: ReturnType<typeof repository>;
  name: string;
  original: ReactNode;
  open: (sha: string) => void;
}) {
  const [target, setTarget] = useState<Target | null>(null);
  const pending = useRef<AbortController | null>(null);
  useEffect(() => {
    let active = true;
    // The chat may be outside a Git repository.
    void repo.resolve(name).catch(() => null).then(found => {
      if (active) setTarget(found);
    });
    return () => {
      active = false;
      pending.current?.abort();
    };
  }, [repo, name]);
  if (!target) return original;

  async function show(change: Target) {
    if (change.kind === 'commit') return open(change.sha);
    // Read the tip on activation. The branch can move while the chat is open.
    pending.current?.abort();
    pending.current = new AbortController();
    const { signal } = pending.current;
    try {
      const { commits } = await git.log(repo.path, { ref: change.ref, limit: 1, fresh: true }, signal);
      if (signal.aborted) return;
      if (commits[0]) return open(commits[0].sha);
    } catch {
      if (signal.aborted) return;
    }
    toast({ title: 'Could not open the latest commit on ' + name, variant: 'destructive' });
  }

  const commit = target.kind === 'commit';
  const Icon = commit ? GitCommitHorizontal : GitBranch;
  const action = commit ? 'Open commit ' + name : 'Open latest commit on branch ' + name;
  return (
    <Tooltip label={action}>
      <Badge
        asChild variant="primary" appearance="outline" size="sm" shape="circle" wrap
        // Leave room for punctuation after a long branch name.
        style={{ maxWidth: 'calc(100% - 1em)' }}
        className={cn(
          'gap-1 text-left break-normal [overflow-wrap:anywhere] hover:border-current',
          commit
            ? 'border-orange-500/40 bg-orange-500/10 text-orange-800 dark:text-orange-300'
            : 'border-sky-500/40 bg-sky-500/10 text-sky-800 dark:text-sky-300',
        )}
      >
        <Button type="button" variant="foreground" size="none" data-copy={name} aria-label={action} onClick={() => show(target)}>
          <Icon className="size-3 shrink-0" aria-hidden="true" />
          <span className="min-w-0">{commit && name.length === 40 ? name.slice(0, 8) : name}</span>
        </Button>
      </Badge>
    </Tooltip>
  );
}

export function useGitMentions(base: Mentions, path: string, open: (sha: string) => void): Mentions {
  const repo = useMemo(() => path ? repository(path) : null, [path]);
  // Opening or closing the diff changes its handler. Keep Markdown components
  // mounted while the rail changes so keyboard focus stays on the badge.
  const showCommit = useRef(open);
  showCommit.current = open;
  useEffect(() => {
    if (repo) return git.watch(repo.path, repo.invalidate);
  }, [repo]);
  return useMemo(() => repo ? {
    ...base,
    git: (name: string, original: ReactNode) => (
      <GitMention key={name} repo={repo} name={name} original={original} open={sha => showCommit.current(sha)} />
    ),
  } : base, [base, repo]);
}
