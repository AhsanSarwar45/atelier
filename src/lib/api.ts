/**
 * Frontend API layer for Atelier
 * Replaces Tauri invoke() calls with HTTP fetch to backend
 */

import type { ProviderSchema } from '@/components/settings/provider-schema';
import { apiUrl } from '@/lib/api-base';
import { CellDetailSchema, GridDetailSchema, GridsResponseSchema, ProposalAnswerSchema, ProposalResponseSchema, TaskActionResponseSchema, TaskCreateResponseSchema, TaskDetailSchema, TasksResponseSchema } from '@/lib/api-schemas';
import type { Project, Tag } from '@/types';
import type { CellDetail, GridActionAnswer, GridDetail, GridOwnerAction, GridsList } from '@/workbench/grids/types';
import { onFolder, onRepository } from '@/workbench/live-wire';
import { invalidate, type Change } from '@/workbench/synced';
import type { OwnerAction, ProposalChoice, Task, TaskEvent, TaskProposal, TaskTypeInfo, TaskTypesChange, TaskTypesListing } from '@/workbench/tasks/types';

/**
 * Input for creating a new project
 */
export interface CreateProjectInput {
  name: string;
  path: string;
}

export type ManifestStorage = 'personal' | 'repository';

export interface ProjectManifest {
  schema_version: number;
  project: { display_name: string; summary: string };
  /** What the project's chats are called (bw-mv45). Absent means the app's own rule. */
  chat_name?: ChatNameSettings;
  /**
   * What tasks need to know: the files whose change shows on screen, as
   * extensions or globs. Absent means the app's own list. Edited in the file.
   */
  tasks?: { visual_files?: string[] };
}

export type ChatNameSource = 'worktree' | 'branch' | 'path';

/** One piece of a chat's name, in the order the manager arranged them. */
export type ChatNamePart =
  | { kind: 'title' }
  | { kind: 'text'; text: string }
  | { kind: 'extract'; source: ChatNameSource; pattern: string };

export interface ChatNameSettings {
  parts: ChatNamePart[];
}

/** What a draft template would call a project's recent chats. */
export interface ChatNamePreview {
  problems: { index: number; message: string }[];
  chats: { sessionId: string; now: string; then: string; namedByOwner: boolean }[];
}

export interface ProjectProbe {
  manifest: ProjectManifest;
  /** What the project tells its agents, in its own words (bw-a9ln.4). */
  instructions: string;
  existing: boolean;
  storage?: ManifestStorage;
  manifestPath?: string;
}

export interface ProjectSettingsAnswer {
  manifest: ProjectManifest;
  /** What the project tells its agents, in its own words (bw-a9ln.4). */
  instructions: string;
  path: string;
  storage: ManifestStorage;
}

/**
 * Input for creating a new tag
 */
export interface CreateTagInput {
  name: string;
  color: string;
}

/**
 * File system entry from directory listing
 */
export interface FsEntry {
  name: string;
  path: string;
  isDirectory: boolean;
}

/**
 * One entry of a directory as the file browser draws it (bw-g3o3.2).
 *
 * A symlink is never followed, so it is a `link` whatever it points at. An
 * entry git ignores is still listed, flagged: the tree dims it or hides it on
 * the user's say-so, which it could not do for something it was never told
 * about.
 */
export interface FsTreeEntry {
  name: string;
  path: string;
  kind: 'dir' | 'file' | 'link';
  /** Bytes. */
  size: number;
  /** Last modified, in milliseconds since the epoch. */
  mtime: number;
  ignored: boolean;
  /** The name starts with a dot. Nothing more is meant by it. */
  hidden: boolean;
}

/** One level of a directory: directories first, then names ignoring case. */
export interface FsTreeResponse {
  /** The directory that was listed, as the server resolved it. */
  dir: string;
  entries: FsTreeEntry[];
}

/** One thing the `@` menu can offer: where it is, and what it is. */
export interface FsFoundPath {
  /** Relative to the root, `/`-separated — exactly what goes after the `@`. */
  path: string;
  kind: 'dir' | 'file';
}

/** What a search of a checkout answers with: the best matches, best first. */
export interface FsFindResponse {
  /** The root that was searched, as the server resolved it. */
  root: string;
  entries: FsFoundPath[];
}

/**
 * A file read back for the viewer (bw-g3o3.2).
 *
 * A binary file is an answer and not an error — `kind: 'binary'` with the size
 * and nothing else, so the viewer can say what it is. Text is decoded UTF-8
 * lossily and capped at 2 MiB, and `sha256` is of the bytes actually read, not
 * of the whole file.
 */
export interface FsReadResponse {
  kind: 'text' | 'binary';
  /** The whole file's size in bytes, whatever was read. */
  size: number;
  /** Last modified, in milliseconds since the epoch. */
  mtime: number;
  text?: string;
  truncated?: boolean;
  sha256?: string;
}

/**
 * What a save answers with: the digest of what is now on disk, so the next
 * save can be checked against it without a read in between (bw-g3o3.8).
 */
export interface FsWriteResponse {
  sha256: string;
  size: number;
  mtime: number;
}

/** Where something ended up after a call that changed the tree (bw-5gax). */
export interface FsPathMoved {
  /** The absolute path afterwards. */
  path: string;
}

/**
 * Reads already on their way, by what they are reading.
 *
 * A screen is built from many parts and several of them ask for the same thing
 * as it opens — the project list four times over, the memory twice. Each of those was a separate journey to
 * the server, so the user waited for the same answer several times over
 * (bw-uiyz.9). Now the first asker's journey is the one everybody waits on.
 *
 * Only reads share, and only while one is actually in the air: nothing is kept
 * after it lands, so nobody is ever handed a stale answer. The answer itself is
 * shared rather than copied, so callers must treat what comes back as read-only
 * — which every caller here already does.
 */
const readsInFlight = new Map<string, Promise<unknown>>();

/**
 * How long a read may go unanswered before the app gives up on it.
 *
 * Nothing here used to have a deadline, and a read the browser never managed to
 * send — queued behind a stream that never ends, sitting on a socket whose peer
 * had quietly gone — simply never settled. The screen waiting on it drew its
 * spinner until the page was reloaded, with no error and no way back (bw-zkh4).
 * A deadline turns every one of those, including the causes nobody has found
 * yet, into something a screen can draw and a reader can try again.
 */
export const DEADLINE_MS = 10_000;

/** What a read takes, on top of the browser's own options. */
export interface ReadOptions extends RequestInit {
  /** How long to wait for an answer. {@link DEADLINE_MS} unless said otherwise. */
  deadlineMs?: number;
}

/**
 * One signal that fires when either of two do, so a caller's own cancel and the
 * deadline can both end the same read. `AbortSignal.any` would do it in a line
 * and is too new to rely on everywhere this runs.
 */
function eitherOf(theirs: AbortSignal | null | undefined, deadline: AbortSignal): AbortSignal {
  if (!theirs) return deadline;
  const both = new AbortController();
  const follow = (s: AbortSignal) => {
    if (s.aborted) both.abort(s.reason);
    else s.addEventListener('abort', () => both.abort(s.reason), { once: true });
  };
  follow(theirs);
  follow(deadline);
  return both.signal;
}

/** `https:`, `data:` or `blob:` at the front of an address that says where it is by itself. */
const WHOLE_ADDRESS = /^[a-z][a-z\d+.-]*:/i;

/**
 * The one place in the app that asks the server for anything. It takes a path
 * of the server's, or a whole address as an image on the page carries one.
 *
 * Everything else goes through here — this file's own reads, and every screen
 * that wants the raw answer rather than the parsed one — so a read cannot be
 * written without a deadline by forgetting to add one. A read that runs out of
 * time fails in words a screen can draw, rather than as an abort nobody prints.
 *
 * It is also where nothing is kept. Everything asked for here is a snapshot of
 * work that changes while the user is looking at it, and its address is the
 * same after anything moves as it was before — so there is no name a stale copy
 * could ever be asked about by. The server says so on every answer it gives;
 * this is the same thing said on the way out, so a browser that never saw the
 * header still does not draw a board out of a copy it kept (bw-8um.3.18).
 */
export async function request(path: string, options?: ReadOptions): Promise<Response> {
  const { deadlineMs, signal, ...rest } = options ?? {};
  const wait = deadlineMs ?? DEADLINE_MS;
  const deadline = AbortSignal.timeout(wait);
  try {
    return await fetch(WHOLE_ADDRESS.test(path) ? path : apiUrl(path), {
      ...rest,
      cache: 'no-store',
      signal: eitherOf(signal, deadline),
    });
  } catch (e) {
    // Only the deadline's own firing is reworded: a caller that cancelled its
    // read already knows why, and the browser's network errors say something.
    if (deadline.aborted && !signal?.aborted) {
      throw new Error(
        `no response from the app in ${Math.round(wait / 1000)}s. The server may be down or busy.`,
      );
    }
    throw e;
  }
}

/**
 * Whether the app answers at all, waiting no longer than told to. An answer of
 * any kind counts, a refusal included: the question is whether it is up.
 */
export async function reachable(path: string, deadlineMs: number): Promise<boolean> {
  try {
    await request(path, { deadlineMs });
    return true;
  } catch {
    return false;
  }
}

/**
 * Fetch an API path and turn a failed response into an error.
 */
function fetchApi<T>(path: string, options?: ReadOptions): Promise<T> {
  const method = options?.method ?? 'GET';
  // A caller that brought its own cancel wants to cancel its own read and
  // nobody else's, so it does not join or become a shared one.
  const shareable = method === 'GET' && !options?.signal;
  if (!shareable) return readApi<T>(path, options);

  const waiting = readsInFlight.get(path);
  if (waiting) return waiting as Promise<T>;

  const journey = readApi<T>(path, options).finally(() => {
    readsInFlight.delete(path);
  });
  readsInFlight.set(path, journey);
  return journey;
}

/**
 * A call the server turned away, with everything it said about it.
 *
 * The message is the whole of what most callers want and is left exactly as it
 * has always read — `API error: <status> <what the server said>` — because
 * several screens strip that prefix off to put the server's own sentence in
 * front of a reader, and one of them is the Git panel.
 *
 * What is new is underneath it. Some refusals carry more than a sentence: a
 * remote git call that failed for want of an unlocked SSH key answers 401 and
 * says so in its body, and a caller can only offer to help if that reaches it.
 * Flattening the answer to a string is what used to lose it.
 */
export class ApiError extends Error {
  constructor(
    message: string,
    /** The status the server responded with. */
    readonly status: number,
    /** The parsed body, when there was one to parse. */
    readonly body?: unknown,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

async function readApi<T>(path: string, options?: ReadOptions): Promise<T> {
  const res = await request(path, {
    ...options,
    headers: {
      'Content-Type': 'application/json',
      ...options?.headers,
    },
  });
  if (!res.ok) {
    let detail = res.statusText;
    let said: unknown;
    try {
      said = await res.json();
      if ((said as { error?: string })?.error) detail = (said as { error: string }).error;
    } catch { /* no JSON body */ }
    throw new ApiError(`API error: ${res.status} ${detail}`, res.status, said);
  }
  // Handle 204 No Content (archive/unarchive/delete endpoints)
  if (res.status === 204 || res.headers.get('content-length') === '0') {
    return undefined as T;
  }
  return res.json();
}

/**
 * Projects API
 */
export const projects = {
  list: () => fetchApi<Project[]>('/api/projects'),

  create: (data: CreateProjectInput) => fetchApi<Project>('/api/projects', {
    method: 'POST',
    body: JSON.stringify(data),
  }),

  update: (id: string, data: Partial<Project>) => fetchApi<Project>(`/api/projects/${id}`, {
    method: 'PATCH',
    body: JSON.stringify(data),
  }),

  delete: (id: string) => fetchApi<void>(`/api/projects/${id}`, { method: 'DELETE' }),

  archive: (id: string) => fetchApi<void>(`/api/projects/${id}/archive`, { method: 'PATCH' }),

  unarchive: (id: string) => fetchApi<void>(`/api/projects/${id}/unarchive`, { method: 'PATCH' }),

  touch: (id: string) => fetchApi<void>(`/api/projects/${id}/touch`, { method: 'POST' }),

  listAll: () => fetchApi<Project[]>('/api/projects?include_archived=true'),

  probe: (path: string) => fetchApi<ProjectProbe>('/api/projects/probe', {
    method: 'POST', body: JSON.stringify({ path }),
  }),

  initialize: (path: string, storage: ManifestStorage, manifest: ProjectManifest, instructions = '') =>
    fetchApi<Project>('/api/projects/initialize', {
      method: 'POST', body: JSON.stringify({ path, storage, manifest, instructions }),
    }),

  settings: (id: string) => fetchApi<ProjectSettingsAnswer>(`/api/projects/${id}/settings`),

  updateSettings: (id: string, manifest: ProjectManifest, instructions = '') =>
    fetchApi<ProjectSettingsAnswer>(`/api/projects/${id}/settings`, {
      method: 'PATCH', body: JSON.stringify({ ...manifest, instructions }),
    }),

  chatNamePreview: (projectId: string, chatName: ChatNameSettings) =>
    fetchApi<ChatNamePreview>('/api/workbench/chat-name/preview', {
      method: 'POST', body: JSON.stringify({ projectId, chatName }),
    }),

  moveSettings: (id: string, storage: ManifestStorage) =>
    fetchApi<ProjectSettingsAnswer>(`/api/projects/${id}/settings/move`, {
      method: 'POST', body: JSON.stringify({ storage }),
    }),
};

/** One line of the composer's `@` menu (bw-mi3s.4). */
export interface MentionOffer {
  kind: 'file' | 'chat' | 'skill' | 'diff' | 'task' | 'grid';
  /** What goes after `@kind:` — or, for a file, after `@`. A diff's is its path. */
  id: string;
  /** A file's name, a task's or a grid's title, a chat's or a skill's name. */
  label: string;
  /** Read after it, dimmed: a file's folder, a chat's last activity, a skill's description. */
  detail?: string;
  folder?: boolean;
  status?: string;
  provider?: string;
  projectId?: string;
}

/** Where the `@` is being typed, which decides what it offers. */
/** The user's Use tasks switch: the app's choice, a project's own, and what applies. */
/** One tasks setting: the app's choice, the project's own (`null` follows the app) and what applies. */
export interface TasksSetting {
  install: boolean;
  project: boolean | null;
  enabled: boolean;
}

/** Require merge's target branch: the app's, the project's own (`null` follows the app) and what applies (`null`: the repository's default branch). */
export interface TasksBranchSetting {
  install: string | null;
  project: string | null;
  branch: string | null;
}

/** Use tasks at the top level, Require approval under `approval`, Require merge under `merge` and its branch under `mergeBranch`. */
export interface TasksSwitchState extends TasksSetting {
  approval: TasksSetting;
  merge?: TasksSetting;
  mergeBranch?: TasksBranchSetting;
}

export type TasksSettingName = 'enabled' | 'approval' | 'merge';

export interface MentionPlace {
  /** The folder the chat works in: its files and its skills. */
  cwd: string;
  /** The project's folder. */
  project: string | null;
  projectId: string | null;
  /** The chat asking, which is not offered to itself. */
  session: string | null;
  /** The user turned tasks off here: the menu offers no tasks or grids. */
  tasksOff?: boolean;
}

function mentionAddress(place: MentionPlace, more: Record<string, string>): string {
  const query = new URLSearchParams();
  query.set('cwd', place.cwd);
  if (place.project) query.set('project', place.project);
  if (place.projectId) query.set('projectId', place.projectId);
  if (place.session) query.set('session', place.session);
  for (const [key, value] of Object.entries(more)) query.set(key, value);
  return `/api/workbench/mention?${query}`;
}

export const mention = {
  /**
   * Files, tasks, chats and skills that answer what was typed after an `@`,
   * grouped by kind with the best group first. The order is the server's.
   */
  search: (place: MentionPlace, q: string, limit = 20, signal?: AbortSignal, kind?: MentionOffer['kind']) =>
    // `pending` names the kinds not ready in time — the files of a very big
    // folder — which the menu asks for again.
    fetchApi<{ items: MentionOffer[]; pending?: MentionOffer['kind'][] }>(
      mentionAddress(place, { q, limit: String(limit), ...(kind ? { kind } : {}) }),
      signal ? { signal } : undefined,
    ),

  /** The names of `kind:id` references nobody here has seen yet. */
  names: (place: MentionPlace, ids: readonly string[]) =>
    fetchApi<{ items: MentionOffer[] }>(mentionAddress(place, { ids: ids.join(',') })),
};

/**
 * Tags API
 */
export const tags = {
  list: () => fetchApi<Tag[]>('/api/tags'),

  create: (data: CreateTagInput) => fetchApi<Tag>('/api/tags', {
    method: 'POST',
    body: JSON.stringify(data),
  }),

  delete: (id: string) => fetchApi<void>(`/api/tags/${id}`, { method: 'DELETE' }),

  addToProject: (projectId: string, tagId: string) => fetchApi<void>('/api/project-tags', {
    method: 'POST',
    body: JSON.stringify({ projectId, tagId }),
  }),

  removeFromProject: (projectId: string, tagId: string) => fetchApi<void>(
    `/api/project-tags/${projectId}/${tagId}`,
    { method: 'DELETE' }
  ),
};

/**
 * What a repository has changed, in the shape the server parses out of
 * `git status --porcelain=v2 -z` (bw-8dp8).
 *
 * A file is in `staged` when the index differs from HEAD and in `unstaged` when
 * the working tree differs from the index, so a file that was picked and then
 * edited again is in BOTH. That is git's own answer and the panel shows it as
 * git gives it, rather than picking one group and quietly losing the other half
 * of what the file is doing.
 */
export type GitChangeStatus = 'modified' | 'added' | 'deleted' | 'renamed' | 'typechange';

/** One changed file. */
export interface GitChange {
  path: string;
  status: GitChangeStatus;
  /** Where a renamed file came from. Null for every other status. */
  origPath: string | null;
}

/** A file named and nothing more: what is new, and what is in conflict. */
export interface GitPath {
  path: string;
}

/**
 * Where the repository stands: the line of work it is on, how far that is from
 * the shared copy, and every file it has changed.
 */
export interface GitStatus {
  branch: string;
  /** The branch it tracks, or null when it tracks nothing yet. */
  upstream: string | null;
  /**
   * The branch a push would actually write to, when the repository is set up
   * so that is not `upstream`. `null` whenever the two agree, which is nearly
   * always.
   */
  pushTo: string | null;
  /** Commits a push would send — counted against `pushTo` when there is one. */
  ahead: number;
  /** Commits a pull would bring, always counted against `upstream`. */
  behind: number;
  /** No branch at all — sitting on a commit. `branch` is then the sha. */
  detached: boolean;
  staged: GitChange[];
  unstaged: GitChange[];
  untracked: GitPath[];
  conflicted: GitPath[];
  /** Whether the repository has a remote to fetch from and push to. */
  hasRemote?: boolean;
  /** Whether anything has been committed yet. */
  hasCommits?: boolean;
  /** How many stashes are put away. */
  stashes?: number;
  /** What the repository is in the middle of, if anything. */
  operation?: 'merge' | 'rebase' | 'cherry-pick' | 'revert' | null;
}

/** What a mutating call answers when git said nothing else. */
export interface GitOk {
  ok: boolean;
}

/** What a commit leaves behind. */
export interface GitCommitResponse {
  sha: string;
}

/** Where the branch stands against the shared copy, after asking it. */
export interface GitFetchResponse {
  ahead: number;
  behind: number;
}

/**
 * A call that talked to the shared copy. `output` is git's own words, kept
 * whole: a push that was refused explains itself in them.
 */
export interface GitRemoteResponse {
  ok: boolean;
  output: string;
}

/** One line of work the repository holds. */
export interface GitBranch {
  name: string;
  upstream: string | null;
  ahead: number;
  behind: number;
  isRemote: boolean;
}

/** Every line of work, and the one it is on. */
export interface GitBranchesResponse {
  current: string;
  branches: GitBranch[];
}

/**
 * One checkout of a project: the main one, or a worktree standing beside it
 * (bw-ov7a.1).
 */
export interface GitTree {
  /** The directory's own name — what a chat working here is called after. */
  name: string;
  path: string;
  /** Absent when the checkout is detached rather than on a branch. */
  branch: string | null;
  isMain: boolean;
  dirty: boolean;
  ahead: number;
  behind: number;
}

/** Every checkout of a project, and where a new one would be put. */
export interface GitTreesResponse {
  trees: GitTree[];
  place: string;
}

/** One saved change, as the list draws it. */
export interface GitCommit {
  sha: string;
  shortSha: string;
  author: string;
  email: string;
  /** ISO 8601, as git's own `%aI` gives it. */
  date: string;
  subject: string;
  /** What it was built on, oldest parent first. Two or more means a merge. */
  parents: string[];
  /** The names standing here: `HEAD -> main`, `origin/main`, `tag: v1`. */
  refs: string[];
}

/** Recent saved changes, newest first. */
export interface GitLogResponse {
  commits: GitCommit[];
}

/**
 * How much of the history to read, and which part of it (bw-g6zy.2).
 *
 * Every field but `limit` and `skip` is a filter, and git answers all of them
 * itself. Sieving the commits already in hand would only ever search as far
 * back as the panel happens to have read, which is not what a person typing
 * into a search box is asking for.
 */
export interface GitLogQuery {
  /** How many to read. */
  limit?: number;
  /** How many to step over first, so the list can walk further back. */
  skip?: number;
  /** Words to find in the message. Matched as plain text, not as a pattern. */
  grep?: string;
  /** Any part of the author's name or email. */
  author?: string;
  /** The earliest to read: `2026-01-01` and `2 weeks ago` both work. */
  since?: string;
  /** The latest to read, same spelling. */
  until?: string;
  /** One commit by name or by any prefix, looked up beside the words. */
  sha?: string;
  /** Only commits that touched this path, relative to the repository root. */
  file?: string;
  /** The line of work to walk, instead of the one checked out. */
  ref?: string;
  /** The user asked for this explicitly, so git is run rather than a cached answer returned. */
  fresh?: boolean;
}

/**
 * One commit, in full: everything the log carries, plus the whole message,
 * the committer, and which commit the patch beside it was taken against.
 */
export interface GitCommitDetail extends GitCommit {
  /**
   * Who committed it. The same person as the author until the change has been
   * rebased, cherry-picked or applied from a patch — which is the only time
   * the panel draws this at all.
   */
  committer: string;
  committerEmail: string;
  /** ISO 8601. */
  committerDate: string;
  /** The whole message, subject line and all, newlines kept. */
  body: string;
  /** Two parents or more. */
  merge: boolean;
  /**
   * The commit the patch was taken against: the first parent ordinarily, and
   * null for a first commit, which is compared with nothing at all.
   */
  comparedWith: string | null;
}

/** One commit and what it changed, in the same shape `diff` gives. */
export interface GitShowResponse {
  commit: GitCommitDetail;
  files: GitDiffFile[];
}

/**
 * Every working-tree change against HEAD, hunk by hunk (bw-rx1y.2).
 *
 * Staged and unstaged together, which is what `git diff HEAD` says and what a
 * person reading "what has this chat changed" means. The server parses the
 * hunks out of git's own unified patch, so the browser never re-diffs whole
 * files — the LCS in `line-diff.ts` is O(n*m) and is meant for the short
 * fragments a tool call carries, not for a file.
 */
export type GitDiffLineKind = 'context' | 'removed' | 'added';

/** One line of a hunk: what happened to it, and what it says. */
export interface GitDiffLine {
  kind: GitDiffLineKind;
  /** The line without its leading marker and without its newline. */
  text: string;
}

/** One run of changed lines with the few unchanged ones around it. */
export interface GitDiffHunk {
  /** First line of the run on the old side, counting from one. */
  oldStart: number;
  oldLines: number;
  /** First line of the run on the new side, counting from one. */
  newStart: number;
  newLines: number;
  lines: GitDiffLine[];
}

/**
 * The words `status` uses, and two more the diff can say that it cannot: a
 * file git has never been told about, which has nothing in HEAD to compare
 * with, and one a merge left unresolved.
 */
export type GitDiffStatus = GitChangeStatus | 'untracked' | 'conflicted';

/** What a file has changed. */
export interface GitDiffFile {
  /** Relative to the repository root, the way `status` gives it. */
  path: string;
  /** Where a renamed file came from. Null for every other status. */
  oldPath: string | null;
  status: GitDiffStatus;
  additions: number;
  deletions: number;
  /** A file git will not show as text. It carries no hunks. */
  binary: boolean;
  /** Empty for a binary file, a rename that changed nothing, and a file left out. */
  hunks: GitDiffHunk[];
  /**
   * Why an untracked file's contents were left out of the diff: `large`, a
   * file over the server's size limit, or `many`, a file past the total the
   * diff reads. Absent when the file is shown. `git.diffFile` loads it.
   */
  omitted?: 'large' | 'many';
  /** The size of a file left out as `large`, in bytes. */
  bytes?: number;
}

/** Every changed file, ordered by path. */
export interface GitDiffResponse {
  files: GitDiffFile[];
}

/**
 * How long a call that has to reach the shared copy may take. The 10s a read
 * gets is the wait a person is sitting in front of; a fetch over a slow link,
 * or one that stops to ask an ssh agent for a passphrase, is regularly longer
 * than that and failing it at ten seconds reports a network fault that is not
 * there.
 *
 * Two minutes was still far too short for the one call that actually takes
 * time. A branch a hundred commits ahead is twenty megabytes of pack, and a
 * push of that over a home connection's upload runs well past two minutes —
 * so the browser gave up on a push that was going perfectly well, and the
 * server, which had the push inside the request, killed it on the way out
 * (bw-8qrr.1). The server no longer does that; this is the other half. Fifteen
 * minutes is not a wait anybody sits through, and it does not have to be: the
 * toast says what is happening and the user can go and do something else.
 * It exists only so that a call which will never answer eventually stops.
 */
const REMOTE_DEADLINE_MS = 15 * 60_000;

/**
 * Git API
 */
export const git = {
  // The chat's own Git view (bw-8dp8). Every one of these takes the project's
  // working directory — `Project.path`, which `ChatTab` already holds — and the
  // server runs it through its own path check before it shells out to git.
  //
  // The reads take an optional cancel so a panel that is closed, or pointed at
  // another project, stops waiting on the answer to a question nobody is asking
  // any more. Handing one over also opts the read out of being shared, which is
  // what makes a re-read straight after a stage see the new state instead of
  // joining the read that was already in the air.

  /** What the repository has changed, and where its branch stands. */
  status: (path: string, signal?: AbortSignal, fresh?: boolean) => fetchApi<GitStatus>(
    // The server reads a repository once for every window that draws it and
    // hands them all the same answer for a few seconds. `fresh` is a reader
    // who asked for this themselves and is owed a new run of git.
    `/api/git/status?path=${encodeURIComponent(path)}${fresh ? '&fresh=true' : ''}`,
    signal ? { signal } : undefined,
  ),

  /** Make a repository in a folder that has none. */
  init: (path: string) => fetchApi<GitOk>('/api/git/init', {
    method: 'POST',
    body: JSON.stringify({ path }),
  }),

  /** Pick whole files to be saved. Per file, never per hunk (bw-8dp8). */
  addRemote: (path: string, url: string) => fetchApi<GitOk>('/api/git/remote', {
    method: 'POST',
    body: JSON.stringify({ path, url }),
  }),

  stage: (path: string, files: string[]) => fetchApi<GitOk>('/api/git/stage', {
    method: 'POST',
    body: JSON.stringify({ path, files }),
  }),

  /** Put picked files back, leaving what they say on disk alone. */
  unstage: (path: string, files: string[]) => fetchApi<GitOk>('/api/git/unstage', {
    method: 'POST',
    body: JSON.stringify({ path, files }),
  }),

  // The bulk and destructive actions (bw-8nwh.3). The bulk ones send `all`
  // rather than every path the panel happens to be drawing: that list is as
  // old as the last read and the repository is not, so a stage-all built from
  // it would stage the wrong set the moment an agent wrote a file underneath.

  /** Pick up everything changed, new and deleted — `git add -A`. */
  stageAll: (path: string) => fetchApi<GitOk>('/api/git/stage', {
    method: 'POST',
    body: JSON.stringify({ path, all: true }),
  }),

  /** Put all of it back, leaving the working tree alone. */
  unstageAll: (path: string) => fetchApi<GitOk>('/api/git/unstage', {
    method: 'POST',
    body: JSON.stringify({ path, all: true }),
  }),

  /**
   * Discard what these files have changed and not saved. Destructive: git
   * does not store an unstaged edit, so the panel asks before calling this.
   */
  discard: (path: string, files: string[]) => fetchApi<GitOk>('/api/git/discard', {
    method: 'POST',
    body: JSON.stringify({ path, files }),
  }),

  /**
   * Everything tracked back to HEAD and every untracked file gone. What the
   * project ignores is kept — this never reaches a `.env` or a build.
   */
  /** Put staged files back to the last commit, index and working tree both. */
  discardStaged: (path: string, files: string[]) => fetchApi<GitOk>('/api/git/discard', {
    method: 'POST',
    body: JSON.stringify({ path, files, staged: true }),
  }),

  /** Settle conflicted files by taking one side whole. */
  resolve: (path: string, files: string[], side: 'ours' | 'theirs') =>
    fetchApi<GitOk>('/api/git/resolve', {
      method: 'POST',
      body: JSON.stringify({ path, files, side }),
    }),

  /** Give up, or go on with, the merge or rebase under way. */
  operation: (path: string, action: 'abort' | 'continue') =>
    fetchApi<GitOk>('/api/git/operation', {
      method: 'POST',
      body: JSON.stringify({ path, action }),
    }),

  stash: (path: string) => fetchApi<GitOk>('/api/git/stash', {
    method: 'POST',
    body: JSON.stringify({ path }),
  }),

  popStash: (path: string) => fetchApi<GitOk>('/api/git/stash', {
    method: 'POST',
    body: JSON.stringify({ path, pop: true }),
  }),

  discardAll: (path: string) => fetchApi<GitOk>('/api/git/discard', {
    method: 'POST',
    body: JSON.stringify({ path, all: true }),
  }),

  /** Delete files git has never been told about. Destructive; asked about. */
  remove: (path: string, files: string[]) => fetchApi<GitOk>('/api/git/remove', {
    method: 'POST',
    body: JSON.stringify({ path, files }),
  }),

  /** Save the picked files under a message. `amend` rewrites the last one instead. */
  commit: (path: string, message: string, amend?: boolean) =>
    fetchApi<GitCommitResponse>('/api/git/commit', {
      method: 'POST',
      body: JSON.stringify({ path, message, ...(amend === undefined ? {} : { amend }) }),
    }),

  // The three calls that talk to the shared copy each take an optional
  // `passphrase`, for the second go at one that came back wanting an unlocked
  // SSH key (bw-k778). It is sent only when there is one to send, so an
  // ordinary call carries exactly the body it always did; the server uses it
  // for that one call and keeps nothing.

  /** Ask the shared copy where it is, without touching the working tree. */
  /** A commit message written from what is staged. A model runs, so it is slow. */
  generateMessage: (path: string) =>
    fetchApi<{ message: string }>('/api/git/commit-message', {
      method: 'POST',
      body: JSON.stringify({ path }),
      deadlineMs: REMOTE_DEADLINE_MS,
    }),

  /** Take the last commit back, keeping what it saved staged. */
  undoCommit: (path: string) =>
    fetchApi<{ ok: boolean; message: string }>('/api/git/undo-commit', {
      method: 'POST',
      body: JSON.stringify({ path }),
    }),

  fetch: (path: string, passphrase?: string) => fetchApi<GitFetchResponse>('/api/git/fetch', {
    method: 'POST',
    body: JSON.stringify({ path, ...(passphrase === undefined ? {} : { passphrase }) }),
    deadlineMs: REMOTE_DEADLINE_MS,
  }),

  /** Bring in what the shared copy has. */
  pull: (path: string, passphrase?: string) => fetchApi<GitRemoteResponse>('/api/git/pull', {
    method: 'POST',
    body: JSON.stringify({ path, ...(passphrase === undefined ? {} : { passphrase }) }),
    deadlineMs: REMOTE_DEADLINE_MS,
  }),

  /** Send saved changes back. `setUpstream` is for a branch that tracks nothing yet. */
  push: (path: string, setUpstream?: boolean, passphrase?: string) =>
    fetchApi<GitRemoteResponse>('/api/git/push', {
      method: 'POST',
      body: JSON.stringify({
        path,
        ...(setUpstream === undefined ? {} : { setUpstream }),
        ...(passphrase === undefined ? {} : { passphrase }),
      }),
      deadlineMs: REMOTE_DEADLINE_MS,
    }),

  /** Every line of work the repository holds, and the one it is on. */
  branches: (path: string, signal?: AbortSignal) => fetchApi<GitBranchesResponse>(
    `/api/git/branches?path=${encodeURIComponent(path)}`,
    signal ? { signal } : undefined,
  ),

  /** Move to another line of work. `create` starts one from where it stands. */
  checkout: (path: string, branch: string, create?: boolean) =>
    fetchApi<GitOk>('/api/git/checkout', {
      method: 'POST',
      body: JSON.stringify({ path, branch, ...(create === undefined ? {} : { create }) }),
    }),

  /** Make a branch here and move to it. */
  createBranch: (path: string, branch: string) =>
    fetchApi<GitOk>('/api/git/checkout', {
      method: 'POST',
      body: JSON.stringify({ path, branch, create: true }),
    }),

  /** Make a local branch that follows a remote one, and move to it. */
  trackBranch: (path: string, branch: string) =>
    fetchApi<GitOk>('/api/git/checkout', {
      method: 'POST',
      body: JSON.stringify({ path, branch, track: true }),
    }),

  /**
   * Told whenever the repository itself moves — a commit, a push, a checkout,
   * whoever made it and wherever from (bw-8nwh.2). Returns the way to stop.
   *
   * It says only that something moved; the panel answers by reading `status`
   * and `log` again, because those are what it draws and only git knows what
   * they say now. Carried on the window's one connection, tagged `git`, for
   * the same reason every watch is: a stream of its own would spend one of
   * the six a browser allows and never give it back.
   */
  watch: (path: string, onChange: () => void) => onRepository(path, onChange),

  // A project's checkouts, which is what "where will this chat work" is
  // chosen from (bw-ov7a.3). Keyed by a name a person types.

  /** Every checkout of the project, and where a new one would be put. */
  trees: (path: string, signal?: AbortSignal) => fetchApi<GitTreesResponse>(
    `/api/git/trees?path=${encodeURIComponent(path)}`,
    signal ? { signal } : undefined,
  ),

  /**
   * Make a worktree called `name`, checked out on `branch`. `create` starts
   * that branch rather than expecting it, and `base` says where it starts —
   * the checkout's own commit when nothing is named.
   */
  newTree: (path: string, name: string, branch: string, create?: boolean, base?: string) =>
    fetchApi<GitTree>('/api/git/trees', {
      method: 'POST',
      body: JSON.stringify({
        path,
        name,
        branch,
        ...(create === undefined ? {} : { create }),
        ...(base === undefined ? {} : { base }),
      }),
    }),

  /**
   * Every working-tree change against HEAD, hunk by hunk — what the chat draws
   * in place of its transcript (bw-rx1y.2). Takes the cancel the other reads
   * take, for the same reason: a diff that is closed, or pointed at another
   * worktree, stops waiting on an answer nobody is asking for any more.
   */
  diff: (path: string, signal?: AbortSignal) => fetchApi<GitDiffResponse>(
    `/api/git/diff?path=${encodeURIComponent(path)}`,
    signal ? { signal } : undefined,
  ),

  /**
   * One file of the working-tree diff, whole, by its path from the repository
   * root. How the diff loads a file it left out (`GitDiffFile.omitted`).
   */
  diffFile: (path: string, file: string, signal?: AbortSignal) => fetchApi<GitDiffResponse>(
    `/api/git/diff?path=${encodeURIComponent(path)}&file=${encodeURIComponent(file)}`,
    signal ? { signal } : undefined,
  ),

  /**
   * Recent saved changes, newest first, narrowed by whatever was asked for.
   *
   * A filter left empty is left off the request entirely rather than sent as
   * a blank: `--grep=` matches every commit there is, and a search box that
   * has just been cleared means the opposite of that.
   */
  log: (path: string, query: GitLogQuery = {}, signal?: AbortSignal) => {
    // Built manually rather than with URLSearchParams, which spells a space as
    // `+`: every other call in this file encodes its path the one way, and a
    // project path is the last thing that should read differently here.
    const asked = [
      `path=${encodeURIComponent(path)}`,
      `limit=${query.limit ?? 50}`,
    ];
    if (query.skip) asked.push(`skip=${query.skip}`);
    for (const name of ['grep', 'author', 'since', 'until', 'sha', 'file', 'ref'] as const) {
      const value = query[name]?.trim();
      if (value) asked.push(`${name}=${encodeURIComponent(value)}`);
    }
    if (query.fresh) asked.push('fresh=true');
    return fetchApi<GitLogResponse>(
      `/api/git/log?${asked.join('&')}`,
      signal ? { signal } : undefined,
    );
  },

  /**
   * One commit: who made it, what they said, and the patch it carries
   * (bw-g6zy.2). `sha` may be any prefix long enough for git to resolve, so
   * the name a person pasted out of the log opens the commit it came from.
   */
  show: (path: string, sha: string, signal?: AbortSignal) => fetchApi<GitShowResponse>(
    `/api/git/show?path=${encodeURIComponent(path)}&sha=${encodeURIComponent(sha)}`,
    signal ? { signal } : undefined,
  ),
};

/**
 * File System API
 */
export const fs = {
  list: (path: string) => fetchApi<{ entries: FsEntry[] }>(
    `/api/fs/list?path=${encodeURIComponent(path)}`
  ),

  exists: (path: string) => fetchApi<{ exists: boolean }>(
    `/api/fs/exists?path=${encodeURIComponent(path)}`
  ),

  /** Whether each of many paths exists, in one request (bw-fbzd.9). */
  existsMany: (paths: string[]) => fetchApi<{ exists: Record<string, boolean> }>(
    '/api/fs/exists',
    { method: 'POST', body: JSON.stringify({ paths }) },
  ),

  roots: () => fetchApi<{ home: string; roots: string[] }>('/api/fs/roots'),

  /**
   * One level of a directory for the file tree, with git's ignore rules
   * applied but not obeyed: an ignored entry comes back flagged rather than
   * missing. `.git` is never listed.
   */
  tree: (dir: string, signal?: AbortSignal) => fetchApi<FsTreeResponse>(
    `/api/fs/tree?dir=${encodeURIComponent(dir)}`,
    signal ? { signal } : undefined,
  ),

  /**
   * The files and folders of a checkout whose names answer what was typed
   * after an `@`, best first (bw-gr8y.7).
   *
   * Unlike `tree`, this one OBEYS git's ignore rules rather than flagging
   * them: a build artefact is not a file anybody means to point an agent at.
   * The order is the server's and is not to be re-sorted here — a basename hit
   * comes before a path hit, and the shorter path settles a tie.
   */
  find: (root: string, q: string, limit = 20, signal?: AbortSignal) => fetchApi<FsFindResponse>(
    `/api/fs/find?root=${encodeURIComponent(root)}&q=${encodeURIComponent(q)}&limit=${limit}`,
    signal ? { signal } : undefined,
  ),

  /** The text of a file, or the news that it is binary. */
  read: (path: string, signal?: AbortSignal) => fetchApi<FsReadResponse>(
    `/api/fs/read?path=${encodeURIComponent(path)}`,
    signal ? { signal } : undefined,
  ),

  /**
   * Replace a file's whole text.
   *
   * `ifSha` is the `sha256` the read handed over: the server compares it with
   * what is on disk now and answers 409 when they differ, rather than throwing
   * away whatever was written in between. The write itself lands through a
   * temp file and a rename, so the path is never a half-written file.
   */
  write: (path: string, text: string, ifSha?: string | null) =>
    fetchApi<FsWriteResponse>('/api/fs/write', {
      method: 'PUT',
      body: JSON.stringify(ifSha ? { path, text, ifSha } : { path, text }),
    }),

  /**
   * Give a file or folder another name in the folder it is already in
   * (bw-5gax.2).
   *
   * `root` is the checkout the path lives in, and the server proves the path is
   * inside it before touching anything — the client naming it is not the guard.
   * `name` is a name and never a path: a rename does not move a file. A name
   * already in use answers 409 rather than replacing what is there, the way a
   * stale save does.
   */
  rename: (root: string, path: string, name: string) =>
    fetchApi<FsPathMoved>('/api/fs/rename', {
      method: 'POST',
      body: JSON.stringify({ root, path, name }),
    }),

  /**
   * Put a file or folder in the desktop's own trash (bw-5gax.3).
   *
   * The trash and not an unlink, and the screen says so before it is asked:
   * this is the one call in the app that cannot be undone from inside it, and
   * every machine already has a place for "removed, but not yet destroyed".
   * A path outside the named checkout is refused by the SERVER, so this being
   * offered only for paths inside one is a courtesy and not the guard.
   */
  remove: (root: string, path: string) =>
    fetchApi<FsPathMoved>('/api/fs/delete', {
      method: 'POST',
      body: JSON.stringify({ root, path }),
    }),

  /**
   * Make an empty file or an empty folder in `dir` (bw-5gax.4).
   *
   * A name already in use answers 409, refused by the same call that would have
   * created the file rather than by a look beforehand — so there is no window
   * between the looking and the making for something else to take the name.
   */
  create: (root: string, dir: string, name: string, kind: 'file' | 'dir') =>
    fetchApi<FsPathMoved>('/api/fs/create', {
      method: 'POST',
      body: JSON.stringify({ root, dir, name, kind }),
    }),

  /**
   * Copy a file or folder beside itself, under the first free `… copy` name
   * (bw-5gax.4).
   *
   * The name is the server's to choose and is handed back: a duplicate is made
   * to be edited, and asking for a name up front is a dialog for a decision the
   * reader has not made yet.
   */
  duplicate: (root: string, path: string) =>
    fetchApi<FsPathMoved>('/api/fs/duplicate', {
      method: 'POST',
      body: JSON.stringify({ root, path }),
    }),

  /**
   * Told whenever files move inside `path` — written from a terminal, by an
   * agent working in the checkout, by a build — with the absolute paths that
   * moved (bw-g3o3.3). Returns the way to stop.
   *
   * Carried on the window's one connection, tagged `fs`, for the reason
   * `git.watch` above is: a stream of its own would spend one of the six a
   * browser allows and never give it back. The server turns away `.git`,
   * `node_modules`, `target` and whatever the project's `.gitignore` forgets,
   * so what arrives here is only what a tree would draw.
   */
  watch: (path: string, onChange: (paths: string[]) => void) => onFolder(path, onChange),

  /**
   * Open a path in an outside program. `finder` is whatever the machine opens
   * that kind of file with; the two editors take a line to sit on, which the
   * default program has no way to be told (bw-khe.13).
   */
  openExternal: (path: string, target: 'vscode' | 'cursor' | 'finder', line?: number | null) =>
    fetchApi<{ success: boolean }>('/api/fs/open-external', {
      method: 'POST',
      body: JSON.stringify(line == null ? { path, target } : { path, target, line }),
    }),
};

/**
 * Version check response
 */
export interface VersionCheckResponse {
  current: string;
  latest: string | null;
  update_available: boolean;
  download_url: string | null;
  release_notes: string | null;
  asset_url: string | null;
  checksums_url: string | null;
  /**
   * The version the user asked not to be told about again.
   *
   * `update_available` is left true by a skip — the update still exists, and
   * About goes on offering it. Only the notice reads this, and only to decide
   * whether to keep quiet.
   */
  skipped_version?: string | null;
  /** `homebrew` or `standalone`; what updating will actually do depends on it. */
  install_method?: string | null;
}

/**
 * Update response
 */
export interface UpdateResponse {
  status?: string;
  message?: string;
  error?: string;
}

/**
 * Version API
 */
export const version = {
  /**
   * The running version and the newest released one.
   *
   * The release is cached by the server for an hour so GitHub is not asked on
   * every page load. `refresh` asks anyway, which is what the About section's
   * Check now does — an hour-old answer is exactly what somebody who has just
   * heard about a release would be looking past.
   */
  check: (refresh = false) =>
    fetchApi<VersionCheckResponse>(`/api/version/check${refresh ? '?refresh=true' : ''}`),
};

/**
 * Update API
 */
export const update = {
  /**
   * Start an update. Answers as soon as it has started, not when it is done.
   *
   * How far it has got arrives on the window's one connection, tagged
   * `update` (live-wire.ts `onUpdate`). This used to hold the request open for
   * the whole download and say nothing until it was over.
   */
  perform: () => fetchApi<UpdateResponse>('/api/update', { method: 'POST' }),
};

/** One provider CLI's version and last update (server/src/routes/provider_updates.rs). */
export interface ProviderUpdate {
  provider: string;
  /** The CLI's product name. */
  name: string;
  /** Its row in Dependencies settings. */
  tool: string;
  found: boolean;
  installed: string | null;
  latest: string | null;
  updateAvailable: boolean;
  skippedVersion: string | null;
  /** Why the latest version is not known. */
  error: string | null;
  run: {
    phase: 'idle' | 'running' | 'done' | 'failed';
    version: string | null;
    failed: string | null;
    /** Only root can change the install, and the system's password window is open. */
    waitingForPassword?: boolean;
  };
}

/** Provider CLI updates. */
export const providerUpdates = {
  /** `refresh` skips the hour the server keeps the latest versions for. */
  list: (refresh = false) =>
    fetchApi<ProviderUpdate[]>(`/api/providers/updates${refresh ? '?refresh=true' : ''}`),
  /** Start an update. Answers once it has started; `list` says how it ended. */
  start: (provider: string) =>
    providerUpdateRequest(`/api/providers/${encodeURIComponent(provider)}/update`, { method: 'POST' }),
  /** Skip a version, or stop skipping with null. */
  skip: (provider: string, version: string | null) =>
    providerUpdateRequest(`/api/providers/${encodeURIComponent(provider)}/update/skip`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ version }),
    }),
};

/** What an adapter on the server says about its provider, beyond its row of `providers.list`. */
export const providers = {
  /** The settings its files can hold, or a refusal for a provider with none. */
  settingsSchema: (provider: string) =>
    fetchApi<ProviderSchema>(`/api/providers/${encodeURIComponent(provider)}/settings-schema`),
};

/** Neither write has a body to read; a refusal is a sentence for the user. */
async function providerUpdateRequest(path: string, init: RequestInit): Promise<void> {
  const answer = await request(path, init);
  if (!answer.ok) throw new Error((await answer.text()) || `Request failed (${answer.status})`);
}

/** What the user has said about updates (server/src/routes/update_settings.rs). */
export interface UpdateSettings {
  /** The version they asked not to be told about again, or null for none. */
  skippedVersion: string | null;
}

/** Read what the server holds about updates. */
export async function updateSettings(): Promise<UpdateSettings> {
  const answer = await request('/api/settings/update');
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as UpdateSettings;
}

/**
 * Skip a version, or take a skip back with null. Answers what the server holds.
 *
 * Kept by the server rather than in this browser: Atelier answers the whole
 * network, so a skip made at the desk has to silence the phone too.
 */
export async function saveUpdateSettings(settings: UpdateSettings): Promise<UpdateSettings> {
  const answer = await request('/api/settings/update', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as UpdateSettings;
}

/**
 * Which shell the terminal opens, as the server holds it.
 *
 * `shell` is what was chosen, or null for nothing chosen. `default` is what
 * this computer would open on its own, and `available` is what it lists in
 * /etc/shells — a set of suggestions, not a limit, since a shell installed
 * anywhere else is still a shell.
 */
export interface TerminalShell {
  shell: string | null;
  default: string;
  available: string[];
}

/**
 * Read the shell setting.
 *
 * Through `request` rather than `fetchApi`, for the sake of the refusal: the
 * server answers a path it cannot run with one sentence naming that path
 * (server/src/terminal/settings.rs), written for the user who typed it, and
 * the form under the field draws it as it stands. Anything that reworded it
 * here would be showing what this file guessed instead of what the server
 * looked at.
 */
export async function terminalSettings(): Promise<TerminalShell> {
  const answer = await request('/api/settings/terminal');
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as TerminalShell;
}

/**
 * Choose the shell, or clear the choice with null. Answers with the setting as
 * it stands afterwards, so the screen redraws from the server rather than from
 * what it hoped the server did.
 */
export async function saveTerminalSettings(shell: string | null): Promise<TerminalShell> {
  const answer = await request('/api/settings/terminal', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ shell }),
  });
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as TerminalShell;
}

/**
 * Whether the board can be reached from outside the house, and what it binds
 * and calls itself (server/src/routes/remote_access.rs).
 *
 * `standing` is how far along this computer is, as one word rather than a
 * sentence, so the screen can draw the right next step: `not-installed`,
 * `not-answering`, `needs-sign-in`, `stopped`, `starting`, `unnamed`, `ready`.
 * `wrong` is that step written out, and is null once there is nothing left.
 */
export interface RemoteAccess {
  standing:
    | 'not-installed'
    | 'not-answering'
    | 'needs-sign-in'
    | 'stopped'
    | 'starting'
    | 'unnamed'
    | 'ready';
  wrong: string | null;
  serving: boolean;
  address: string | null;
  homeAddress: string | null;
  bindHost: string | null;
  bindHostDefault: string;
  port: number;
  nextPort: number | null;
  needsRestart: boolean;
  canRestart: boolean;
  renameCommand: string;
}

/** What the switch and the field may change; absent means unchanged. */
export interface RemoteAccessChange {
  serving?: boolean;
  bindHost?: string;
  port?: number;
}

/**
 * A remote access call the app turned away, with anywhere it left to go.
 *
 * The one refusal a reader can act on from this screen is a Tailscale network
 * whose owner has never allowed Serve; it is put right by visiting an address
 * Tailscale hands back. A sentence with that URL in the middle of it is not
 * something a screen can make clickable, so the link is carried beside the
 * sentence and the section draws it as a step (bw-ar1o).
 */
export class RemoteAccessRefused extends Error {
  constructor(
    message: string,
    /** Where to go to put it right, or null when there is nowhere. */
    readonly link: string | null,
  ) {
    super(message);
    this.name = 'RemoteAccessRefused';
  }
}

/**
 * How long to wait on a remote access call before giving up on it.
 *
 * Every one of them asks Tailscale, and the server gives each question it
 * asks six seconds before it stops waiting; turning serving on asks several
 * in a row. So the honest limit here is well past the ten seconds the rest
 * of the app gets — and a reader who waited out that ten was told the app
 * might be stopped, which was never what had happened (bw-ar1o).
 */
const TAILSCALE_DEADLINE_MS = 45_000;

/** What the app said about a refusal, kept whole. */
async function remoteRefusal(answer: Response): Promise<RemoteAccessRefused> {
  const fallback = `the app responded ${answer.status}`;
  try {
    const said = (await answer.json()) as { error?: string; link?: string };
    return new RemoteAccessRefused(said.error || fallback, said.link ?? null);
  } catch {
    return new RemoteAccessRefused(fallback, null);
  }
}

/** Remote access as it stands, read from Tailscale rather than remembered. */
export async function remoteAccess(): Promise<RemoteAccess> {
  const answer = await request('/api/settings/remote', {
    deadlineMs: TAILSCALE_DEADLINE_MS,
  });
  if (!answer.ok) throw await remoteRefusal(answer);
  return (await answer.json()) as RemoteAccess;
}

/**
 * Change one part of it. Answers with the section as it then stands, read back
 * from Tailscale, so the switch shows what is true and not what was asked for.
 */
export async function saveRemoteAccess(change: RemoteAccessChange): Promise<RemoteAccess> {
  const answer = await request('/api/settings/remote', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(change),
    deadlineMs: TAILSCALE_DEADLINE_MS,
  });
  if (!answer.ok) throw await remoteRefusal(answer);
  return (await answer.json()) as RemoteAccess;
}

/**
 * Ask the app to stop, so whatever starts it brings it back on what was saved.
 *
 * It answers before it goes, so this resolving means the restart began — not
 * that the app is back. The screen waits for the door to reopen itself.
 */
export async function restartApp(): Promise<void> {
  const answer = await request('/api/settings/remote/restart', { method: 'POST' });
  if (!answer.ok) throw await remoteRefusal(answer);
}

export interface SearchSettings {
  provider: string | null;
  profile: string | null;
  model: string | null;
  effort: string | null;
  timeLimitSeconds: number;
}

/** How the AI search runs, as the server holds it (server/src/routes/search_settings.rs). */
export async function searchSettings(): Promise<SearchSettings> {
  const answer = await request('/api/settings/search');
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as SearchSettings;
}

/** Which agent writes commit messages; every field null leaves it to the app. */
export interface CommitMessageSettings {
  provider: string | null;
  profile: string | null;
  model: string | null;
  effort: string | null;
}

export async function commitMessageSettings(): Promise<CommitMessageSettings> {
  const answer = await request('/api/settings/commit-message');
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as CommitMessageSettings;
}

export async function saveCommitMessageSettings(
  settings: CommitMessageSettings,
): Promise<CommitMessageSettings> {
  const answer = await request('/api/settings/commit-message', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as CommitMessageSettings;
}

/** Save every field as it now stands; answers what the server then holds. */
export async function saveSearchSettings(settings: SearchSettings): Promise<SearchSettings> {
  const answer = await request('/api/settings/search', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as SearchSettings;
}

export interface MemorySettings {
  /** `null` is no limit, which is what an Atelier nobody has configured does. */
  limitGb: number | null;
}

/** Whether a chat stopped by a usage limit resumes once it resets, and the
 * usage level at which each account stops every chat on it
 * (server/src/routes/limit_settings.rs). */
export interface LimitSettings {
  autoResume: boolean;
  /** Each account's stop level in percent (10–100), by `provider/profile`
   * key. An account without one never stops. */
  stopAt: Record<string, number>;
  /** The accounts stopped at their level right now. Answered, never saved. */
  stopped: string[];
}

export async function limitSettings(): Promise<LimitSettings> {
  const answer = await request('/api/settings/limits');
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as LimitSettings;
}

/** Save the usage limit settings; answers what the server then holds. */
export async function saveLimitSettings(settings: Omit<LimitSettings, 'stopped'>): Promise<LimitSettings> {
  const answer = await request('/api/settings/limits', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as LimitSettings;
}

/** How much memory one chat may hold (server/src/routes/memory_settings.rs). */
export async function memorySettings(): Promise<MemorySettings> {
  const answer = await request('/api/settings/memory');
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as MemorySettings;
}

/** Set or clear the limit; answers what the server then holds. */
export async function saveMemorySettings(settings: MemorySettings): Promise<MemorySettings> {
  const answer = await request('/api/settings/memory', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(settings),
  });
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as MemorySettings;
}

/** One cleanup rule (server/src/workbench/cleanup.rs). */
export interface CleanupConditions {
  workflowId?: string | null;
  workflowStates?: string[] | null;
  taskStates?: string[] | null;
  chatStates?: string[] | null;
  gitStates?: string[] | null;
  includeShared?: boolean;
  includeReused?: boolean;
  includeUnpushed?: boolean;
  includeRetained?: boolean;
}

export interface CleanupDecision {
  action: 'delete' | 'keep' | 'failed';
  path: string;
  reason: string;
}

export interface StorageRule {
  id: string;
  enabled: boolean;
  amount: number;
  unit: 'days' | 'weeks' | 'months';
  delete: 'chats' | 'archive' | 'images' | 'files' | 'output' | 'worktrees';
  conditions?: CleanupConditions | null;
  projectId?: string | null;
}

export interface StorageRunReport {
  worktrees?: CleanupDecision[];
  at: string;
  chats: number;
  archived?: number;
  trimmed?: number;
  images: number;
  files: number;
  bytes: number;
  failed: number;
  error?: string | null;
  remaining: number;
}

export interface StorageRules {
  rules: StorageRule[];
  lastRun: StorageRunReport | null;
}

export interface StorageEffect {
  worktrees?: CleanupDecision[];
  id: string;
  chats: number;
  items: number;
  bytes: number;
}

/** One kind of thing Atelier stores. The files of a provider have the provider's id. */
export type StoragePartId = string;
export type StorageAgeId = 'week' | 'month' | 'quarter' | 'half' | 'year' | 'older';

/** What the app takes on disk (server/src/workbench/disk_usage.rs). */
export interface StorageUsage {
  total: number;
  parts: { id: StoragePartId; bytes: number }[];
  disk: { free: number; total: number } | null;
  unusedChatBytes: number | null;
  /** Freed space goes back to the disk on its own (after one shrink). */
  reclaims: boolean;
  /** Stored files no chat shows; `allowed` is false while they can't be deleted from this copy. */
  unusedFiles: { files: number; bytes: number; allowed: boolean };
  archived: number;
  chats: number;
  ages: { id: StorageAgeId; chats: number; bytes: number; media: number }[];
  index: { chats: number; measured: number; ready: boolean };
}

async function storageAnswer<T>(answer: Response): Promise<T> {
  if (!answer.ok) throw new Error((await answer.text()) || `the app responded ${answer.status}`);
  return (await answer.json()) as T;
}

const JSON_HEADERS = { 'Content-Type': 'application/json' };

/** One of the largest chats. */
export interface StorageChat {
  id: string;
  title: string | null;
  projectId: string;
  lastAt: string;
  bytes: number;
  /** Images and files only this chat shows. */
  media: number;
  active: boolean;
}

/** One archived chat (server/src/workbench/store/maintenance.rs). */
export interface ArchivedChat {
  id: string;
  title: string | null;
  provider: string;
  projectId: string;
  lastAt: string;
  archivedAt: string;
  bytes: number;
  size: number;
}

const post = (path: string, body?: unknown, deadlineMs?: number) =>
  request(path, { method: 'POST', headers: JSON_HEADERS, body: body === undefined ? undefined : JSON.stringify(body), deadlineMs });

export const storage = {
  usage: async (fresh = false) => storageAnswer<StorageUsage>(await request(`/api/storage${fresh ? '?fresh=true' : ''}`)),
  rules: async () => storageAnswer<StorageRules>(await request('/api/storage/rules')),
  saveRules: async (rules: StorageRule[]) =>
    storageAnswer<StorageRules>(await request('/api/storage/rules', { method: 'PUT', headers: JSON_HEADERS, body: JSON.stringify({ rules }) })),
  preview: async (rules: StorageRule[]) =>
    (await storageAnswer<{ effects: StorageEffect[] }>(await post('/api/storage/preview', { rules }))).effects,
  largest: async (limit = 20) =>
    storageAnswer<{ chats: StorageChat[]; ready: boolean }>(await request(`/api/storage/chats?limit=${limit}`)),
  clearChats: async (ids: string[], action: 'delete' | 'archive') =>
    storageAnswer<{ done: number; failed: number; error: string | null }>(await post('/api/storage/chats', { ids, action }, 15 * 60_000)),
  archived: async () => (await storageAnswer<{ chats: ArchivedChat[] }>(await request('/api/storage/archived'))).chats,
  restore: async (id: string) => storageAnswer<{ ok: true }>(await post('/api/storage/archived/restore', { id }, 5 * 60_000)),
  deleteArchive: async (id: string) => storageAnswer<{ ok: true }>(await post('/api/storage/archived/delete', { id }, 5 * 60_000)),
  deleteUnused: async () => storageAnswer<{ images: number; files: number }>(await post('/api/storage/unused', undefined, 15 * 60_000)),
  compact: async () => storageAnswer<{ before: number; after: number }>(await post('/api/storage/compact', undefined, 60 * 60_000)),
  run: async () => storageAnswer<StorageRunReport>(await request('/api/storage/run', { method: 'POST', deadlineMs: 15 * 60_000 })),
};

/**
 * Tasks (docs/tasks.md, "HTTP"). The screens act as the user; agents change
 * tasks through `atelier task`, never through here.
 */
/**
 * A write to something the window keeps a copy of (synced.ts). A refusal
 * usually means the copy was out of date (the task had already moved on), so
 * every copy the write names reads again before the error goes back.
 */
async function writing<T>(named: Change[], work: Promise<T>): Promise<T> {
  try {
    return await work;
  } catch (cause) {
    invalidate(named);
    throw cause;
  }
}

/** What a write to a project's tasks can leave out of date. */
const taskCopies = (projectId: string): Change[] => [{ kind: 'tasks', key: projectId }, { kind: 'grids', key: projectId }];

export const tasks = {
  list: async (projectId: string, sessionId?: string | null) => {
    const query = new URLSearchParams({ project: projectId });
    if (sessionId) query.set('session', sessionId);
    const answer = await fetchApi<{ projectId: string; tasks: Task[] }>(`/api/workbench/tasks?${query}`);
    return TasksResponseSchema.parse(answer).tasks;
  },
  get: async (projectId: string, number: number) => {
    const answer = await fetchApi<{ task: Task; events: TaskEvent[] }>(
      `/api/workbench/tasks/${encodeURIComponent(projectId)}/${number}`,
    );
    return TaskDetailSchema.parse(answer);
  },
  types: async () => (await fetchApi<{ types: TaskTypeInfo[] }>('/api/workbench/task-types')).types,
  /** The types a project's tasks may use (or the install's, without one), with those disabled. */
  /** Whether tasks are on for the app, and for a project when one is named. */
  switchState: async (projectId?: string | null) => {
    const query = projectId ? `?${new URLSearchParams({ project: projectId })}` : '';
    return fetchApi<TasksSwitchState>(`/api/workbench/tasks-switch${query}`);
  },
  /** Turn Use tasks (or Require approval) on or off for the app, or for a project (`null` follows the app). */
  setSwitch: async (projectId: string | null | undefined, enabled: boolean | null, setting: TasksSettingName = 'enabled') => {
    const query = projectId ? `?${new URLSearchParams({ project: projectId })}` : '';
    const scope = projectId ? 'project' : 'install';
    return writing([{ kind: 'tasksSwitch', key: projectId || '*' }], fetchApi<TasksSwitchState>(`/api/workbench/tasks-switch${query}`, {
      method: 'PUT',
      body: JSON.stringify(setting === 'enabled' ? { scope, enabled } : { scope, setting, enabled }),
    }));
  },
  /** Set Require merge's target branch for the app, or for a project (`null` or blank forgets it). */
  setMergeBranch: async (projectId: string | null | undefined, branch: string | null) => {
    const query = projectId ? `?${new URLSearchParams({ project: projectId })}` : '';
    const scope = projectId ? 'project' : 'install';
    return writing([{ kind: 'tasksSwitch', key: projectId || '*' }], fetchApi<TasksSwitchState>(`/api/workbench/tasks-switch${query}`, {
      method: 'PUT',
      body: JSON.stringify({ scope, setting: 'mergeBranch', branch }),
    }));
  },
  typesListing: async (projectId?: string | null) => {
    const query = projectId ? `?${new URLSearchParams({ project: projectId })}` : '';
    return fetchApi<TaskTypesListing>(`/api/workbench/task-types${query}`);
  },
  /** Change a scope's task types, or undo a change. A refusal throws an ApiError carrying the server's sentence. */
  changeTypes: async (projectId: string | null | undefined, change: TaskTypesChange) => writing([{ kind: 'taskTypes', key: projectId || '*' }], fetchApi<{ summary: string }>('/api/workbench/task-types', {
    method: 'POST',
    body: JSON.stringify({ ...(projectId ? { project: projectId } : {}), change }),
  })),
  /** One owner action. A refusal throws an ApiError carrying the server's sentence. */
  act: async (projectId: string, number: number, action: OwnerAction, payload?: Record<string, unknown>) => {
    const answer = await writing(taskCopies(projectId), fetchApi<{ task: Task; widget: string | null; summary?: string }>('/api/workbench/task', {
      method: 'POST',
      body: JSON.stringify({ action, actor: 'owner', project: projectId, number, ...(payload ? { payload } : {}) }),
    }));
    return TaskActionResponseSchema.parse(answer);
  },
  /**
   * The user's Create task for grid cells: a task claiming the cells picked
   * (only the gaps among them with `onlyGaps`), in an existing chat or a new
   * one, whose agent is told to start. Answers with the task and its chat.
   */
  createForCells: async (projectId: string, grid: GridTaskCells, chat: string | 'new') => {
    const answer = await writing(taskCopies(projectId), fetchApi<{ task: Task; sessionId: string }>('/api/workbench/task', {
      method: 'POST',
      body: JSON.stringify({ action: 'create', actor: 'owner', project: projectId, grid, chat }),
    }));
    return TaskCreateResponseSchema.parse(answer);
  },
  /** A proposal as it stands now. */
  proposal: async (projectId: string, id: number) => {
    const answer = await fetchApi<{ proposal: TaskProposal }>(
      `/api/workbench/task-proposals/${encodeURIComponent(projectId)}/${id}`,
    );
    return ProposalResponseSchema.parse(answer).proposal;
  },
  /** The user's answer to a proposal; the chat that made it is told. */
  answerProposal: async (projectId: string, id: number, choice: ProposalChoice, note?: string, workIn?: WorkIn) => {
    const payload: Record<string, unknown> = note === undefined ? { choice } : { choice, note };
    if (workIn) payload.workIn = workIn;
    const answer = await writing(taskCopies(projectId), fetchApi<{ proposal: TaskProposal; task: Task | null; summary?: string }>('/api/workbench/task', {
      method: 'POST',
      body: JSON.stringify({ action: 'answer_proposal', actor: 'owner', project: projectId, number: id, payload }),
    }));
    return ProposalAnswerSchema.parse(answer);
  },
  /** The worktrees of chat `sessionId`'s project, with the chats in each. */
  worktrees: async (sessionId: string): Promise<Worktree[]> => {
    const response = await request('/api/workbench/command', {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ type: 'worktrees.list', sessionId }),
    });
    const value = await response.json().catch(() => null) as { trees?: Worktree[]; error?: string } | null;
    if (!response.ok || value?.error || !Array.isArray(value?.trees)) throw new Error(value?.error || "Couldn't load the worktrees.");
    return value.trees;
  },
};

/** One checkout of a project, as `worktrees.list` answers. */
export interface Worktree {
  path: string;
  name: string;
  branch: string | null;
  isMain: boolean;
  dirty: boolean;
  /** The size, once somebody measured it with `worktree.measure`. */
  bytes: number | null;
  chats: Array<{ sessionId: string; title: string | null; state: string }>;
}

/** Where a task's work happens: a new worktree, or an existing one by path. */
export type WorkIn = { new: true } | { path: string };

/** The grid cells an owner's Create task claims: rows times columns, each `*` or ids. */
export interface GridTaskCells {
  slug: string;
  rows: '*' | string[];
  cols: '*' | string[];
  onlyGaps: boolean;
}

/** How long an owner's Re-check or Discover may take: they run the grid's commands first. */
const GRID_LONG_MS = 60 * 60_000;

/** What one grid action names: the grid, and for a cell its row and column. */
export interface GridActionTarget {
  projectId: string;
  slug?: string;
  row?: string;
  col?: string;
}

/**
 * Coverage grids (docs/grids.md, "HTTP"). The screens act as the user; agents
 * change grids through `atelier grid`, never through here.
 */
export const grids = {
  list: async (projectId: string, sessionId?: string | null): Promise<GridsList> => {
    const query = new URLSearchParams({ project: projectId });
    if (sessionId) query.set('session', sessionId);
    const answer = await fetchApi<GridsList>(`/api/workbench/grids?${query}`);
    const parsed = GridsResponseSchema.parse(answer);
    return { projectId: parsed.projectId ?? projectId, grids: parsed.grids, templates: parsed.templates ?? [] };
  },
  get: async (projectId: string, slug: string): Promise<GridDetail> => {
    const answer = await fetchApi<GridDetail>(
      `/api/workbench/grids/${encodeURIComponent(projectId)}/${encodeURIComponent(slug)}`,
    );
    return GridDetailSchema.parse(answer);
  },
  cell: async (projectId: string, slug: string, row: string, col: string): Promise<CellDetail> => {
    const answer = await fetchApi<CellDetail>(
      `/api/workbench/grids/${encodeURIComponent(projectId)}/${encodeURIComponent(slug)}/cells/${encodeURIComponent(row)}/${encodeURIComponent(col)}`,
    );
    return CellDetailSchema.parse(answer);
  },
  /** One owner action. A refusal throws an ApiError carrying the server's sentence. */
  act: async (action: GridOwnerAction, target: GridActionTarget, payload?: Record<string, unknown>) => {
    const long = action === 'verify' || action === 'discover';
    return writing(taskCopies(target.projectId), fetchApi<GridActionAnswer>('/api/workbench/grid', {
      method: 'POST',
      ...(long ? { deadlineMs: GRID_LONG_MS } : {}),
      body: JSON.stringify({
        action,
        actor: 'owner',
        project: target.projectId,
        ...(target.slug ? { slug: target.slug } : {}),
        ...(target.row ? { row: target.row } : {}),
        ...(target.col ? { col: target.col } : {}),
        ...(payload ? { payload } : {}),
      }),
    }));
  },
};
