/**
 * The Git panel's calls, against the route contract they were agreed on
 * (bw-8dp8.5).
 *
 * The server side of this was written at the same time as the panel and by
 * somebody else, against the list of routes on the card and nothing else. That
 * only works if both halves keep to it exactly, and a path or a field name that
 * drifted by one letter is a panel that is simply empty at runtime with nothing
 * on either side saying why. So the URL, the verb and the body of every one of
 * the ten calls are pinned here, in the words the card uses.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';

// Mock fetch globally before importing the module
const mockFetch = vi.fn();
vi.stubGlobal('fetch', mockFetch);

// Import after mocking fetch — must come after vi.stubGlobal
import * as api from '../api'; // eslint-disable-line import/first

function mockResponse(data: unknown, status = 200, statusText?: string) {
  return {
    ok: status >= 200 && status < 300,
    status,
    statusText: statusText ?? (status === 200 ? 'OK' : 'Error'),
    headers: new Headers(),
    json: () => Promise.resolve(data),
  } as Response;
}

/** The one call that was made: where it went, how, and carrying what. */
function theCall(): { url: string; method: string; body: unknown } {
  expect(mockFetch).toHaveBeenCalledTimes(1);
  const [url, options] = mockFetch.mock.calls[0];
  return {
    url: String(url),
    method: options.method ?? 'GET',
    body: options.body === undefined ? undefined : JSON.parse(options.body),
  };
}

const REPO = '/home/somebody/dev/a project';

beforeEach(() => {
  mockFetch.mockReset();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('the reads', () => {
  it('asks for status at the agreed path, with the directory escaped', async () => {
    mockFetch.mockResolvedValue(
      mockResponse({
        branch: 'main',
        upstream: 'origin/main',
        pushTo: null,
        ahead: 1,
        behind: 2,
        detached: false,
        staged: [{ path: 'a.ts', status: 'modified', origPath: null }],
        unstaged: [],
        untracked: [{ path: 'b.ts' }],
        conflicted: [],
      }),
    );

    const status = await api.git.status(REPO);

    const call = theCall();
    expect(call.method).toBe('GET');
    // A space in a project's path is ordinary and would otherwise cut the
    // query string in half.
    expect(call.url).toBe(`/api/git/status?path=${encodeURIComponent(REPO)}`);
    expect(status.branch).toBe('main');
    expect(status.untracked[0].path).toBe('b.ts');
  });

  it('asks for the log with a limit, and fifty of them unless told otherwise', async () => {
    mockFetch.mockResolvedValue(mockResponse({ commits: [] }));

    await api.git.log(REPO);

    expect(theCall().url).toBe(`/api/git/log?path=${encodeURIComponent(REPO)}&limit=50`);
  });

  it('carries the limit it was given', async () => {
    mockFetch.mockResolvedValue(mockResponse({ commits: [] }));

    await api.git.log(REPO, { limit: 20 });

    expect(theCall().url).toContain('&limit=20');
  });

  it('carries every filter the search box set, encoded', async () => {
    mockFetch.mockResolvedValue(mockResponse({ commits: [] }));

    await api.git.log(REPO, {
      limit: 30,
      skip: 30,
      grep: 'paint(text)',
      author: 'someone else',
      since: '2 weeks ago',
      until: '2026-01-01',
      sha: 'abc1234',
      file: 'src/workbench',
      ref: 'main',
    });

    const asked = new URL(theCall().url, 'http://x').searchParams;
    expect(asked.get('limit')).toBe('30');
    expect(asked.get('skip')).toBe('30');
    expect(asked.get('grep')).toBe('paint(text)');
    expect(asked.get('author')).toBe('someone else');
    expect(asked.get('since')).toBe('2 weeks ago');
    expect(asked.get('until')).toBe('2026-01-01');
    expect(asked.get('sha')).toBe('abc1234');
    expect(asked.get('file')).toBe('src/workbench');
    expect(asked.get('ref')).toBe('main');
  });

  it('leaves a filter that was cleared off the request rather than sending it empty', async () => {
    mockFetch.mockResolvedValue(mockResponse({ commits: [] }));

    // `--grep=` matches every commit there is, so a blank must not be sent:
    // a search box that has just been emptied means the whole history back,
    // not a filter that happens to match all of it.
    await api.git.log(REPO, { grep: '   ', author: '', skip: 0 });

    const asked = new URL(theCall().url, 'http://x').searchParams;
    expect(asked.has('grep')).toBe(false);
    expect(asked.has('author')).toBe(false);
    expect(asked.has('skip')).toBe(false);
  });

  it('asks for one commit by the name it was handed', async () => {
    mockFetch.mockResolvedValue(
      mockResponse({
        commit: {
          sha: 'a'.repeat(40),
          shortSha: 'aaaaaaa',
          author: 'Someone',
          email: 'someone@example.test',
          date: '2026-09-21T10:00:00+00:00',
          committer: 'Someone Else',
          committerEmail: 'else@example.test',
          committerDate: '2026-09-21T11:00:00+00:00',
          subject: 'What it does',
          body: 'What it does\n\nWhy.',
          parents: ['b'.repeat(40)],
          refs: ['HEAD -> main'],
          merge: false,
          comparedWith: 'b'.repeat(40),
        },
        files: [],
      }),
    );

    const shown = await api.git.show(REPO, 'abc 123');

    expect(theCall().method).toBe('GET');
    expect(theCall().url).toBe(
      `/api/git/show?path=${encodeURIComponent(REPO)}&sha=${encodeURIComponent('abc 123')}`,
    );
    expect(shown.commit.committer).toBe('Someone Else');
    expect(shown.commit.comparedWith).toBe('b'.repeat(40));
    expect(shown.commit.merge).toBe(false);
  });

  it('asks for the diff at the agreed path, and reads back every field of it', async () => {
    mockFetch.mockResolvedValue(
      mockResponse({
        files: [
          {
            path: 'src/edited.ts',
            oldPath: null,
            status: 'modified',
            additions: 1,
            deletions: 1,
            binary: false,
            hunks: [
              {
                oldStart: 1,
                oldLines: 3,
                newStart: 1,
                newLines: 3,
                lines: [
                  { kind: 'context', text: 'one' },
                  { kind: 'removed', text: 'two' },
                  { kind: 'added', text: 'TWO' },
                ],
              },
            ],
          },
          {
            path: 'new/name.ts',
            oldPath: 'old/name.ts',
            status: 'renamed',
            additions: 0,
            deletions: 0,
            binary: false,
            hunks: [],
          },
          {
            path: 'logo.png',
            oldPath: null,
            status: 'untracked',
            additions: 0,
            deletions: 0,
            binary: true,
            hunks: [],
          },
        ],
      }),
    );

    const diff = await api.git.diff(REPO);

    const call = theCall();
    expect(call.method).toBe('GET');
    expect(call.url).toBe(`/api/git/diff?path=${encodeURIComponent(REPO)}`);
    // The hunk's places are what the panel numbers its gutters from, so a
    // field renamed on the server would draw the wrong line numbers rather
    // than draw nothing and say why.
    expect(diff.files[0].hunks[0]).toEqual({
      oldStart: 1,
      oldLines: 3,
      newStart: 1,
      newLines: 3,
      lines: [
        { kind: 'context', text: 'one' },
        { kind: 'removed', text: 'two' },
        { kind: 'added', text: 'TWO' },
      ],
    });
    // A rename is one file that says where it came from, not a delete and an
    // add the panel would have to pair up itself.
    expect(diff.files[1].status).toBe('renamed');
    expect(diff.files[1].oldPath).toBe('old/name.ts');
    // A file git will not show as text says so and carries nothing to draw.
    expect(diff.files[2].binary).toBe(true);
    expect(diff.files[2].hunks).toEqual([]);
  });

  it('asks for one file of the diff by name', async () => {
    mockFetch.mockResolvedValue(mockResponse({ files: [] }));

    await (api.git as unknown as { diffFile: (path: string, file: string) => Promise<unknown> }).diffFile(
      REPO,
      'out/big file.log',
    );

    const call = theCall();
    expect(call.method).toBe('GET');
    expect(call.url).toBe(
      `/api/git/diff?path=${encodeURIComponent(REPO)}&file=${encodeURIComponent('out/big file.log')}`,
    );
  });

  it('asks for the branches at the agreed path', async () => {
    mockFetch.mockResolvedValue(mockResponse({ current: 'main', branches: [] }));

    await api.git.branches(REPO);

    expect(theCall().url).toBe(`/api/git/branches?path=${encodeURIComponent(REPO)}`);
  });
});

describe('the writes', () => {
  it('stages whole files by name', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.stage(REPO, ['a.ts', 'src/b.ts']);

    expect(theCall()).toEqual({
      url: '/api/git/stage',
      method: 'POST',
      body: { path: REPO, files: ['a.ts', 'src/b.ts'] },
    });
  });

  it('unstages the same way', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.unstage(REPO, ['a.ts']);

    expect(theCall()).toEqual({
      url: '/api/git/unstage',
      method: 'POST',
      body: { path: REPO, files: ['a.ts'] },
    });
  });

  it('stages everything with a flag, not with every path it happens to hold', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.stageAll(REPO);

    // The panel's list is as old as its last read and the repository is not:
    // a stage-all built from stale paths stages the wrong set silently.
    expect(theCall()).toEqual({
      url: '/api/git/stage',
      method: 'POST',
      body: { path: REPO, all: true },
    });
  });

  it('unstages everything the same way', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.unstageAll(REPO);

    expect(theCall()).toEqual({
      url: '/api/git/unstage',
      method: 'POST',
      body: { path: REPO, all: true },
    });
  });

  it('discards named files at the agreed path', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.discard(REPO, ['src/b.ts']);

    expect(theCall()).toEqual({
      url: '/api/git/discard',
      method: 'POST',
      body: { path: REPO, files: ['src/b.ts'] },
    });
  });

  it('discards everything with the same flag the bulk calls use', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.discardAll(REPO);

    expect(theCall()).toEqual({
      url: '/api/git/discard',
      method: 'POST',
      body: { path: REPO, all: true },
    });
  });

  it('removes files git has never been told about, by name and only by name', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.remove(REPO, ['new-file.ts']);

    // No `all` here on purpose: deleting every untracked file at once is what
    // discardAll is for, and it is reached by its own button.
    expect(theCall()).toEqual({
      url: '/api/git/remove',
      method: 'POST',
      body: { path: REPO, files: ['new-file.ts'] },
    });
  });

  it('commits under a message, and says nothing about amending unless asked', async () => {
    mockFetch.mockResolvedValue(mockResponse({ sha: 'deadbeef' }));

    const made = await api.git.commit(REPO, 'a message');

    expect(theCall()).toEqual({
      url: '/api/git/commit',
      method: 'POST',
      body: { path: REPO, message: 'a message' },
    });
    expect(made.sha).toBe('deadbeef');
  });

  it('asks to amend when it is asked to', async () => {
    mockFetch.mockResolvedValue(mockResponse({ sha: 'deadbeef' }));

    await api.git.commit(REPO, 'a message', true);

    expect(theCall().body).toEqual({ path: REPO, message: 'a message', amend: true });
  });

  it('checks out, and only says create when it means it', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true }));

    await api.git.checkout(REPO, 'a-branch', true);

    expect(theCall()).toEqual({
      url: '/api/git/checkout',
      method: 'POST',
      body: { path: REPO, branch: 'a-branch', create: true },
    });
  });
});

describe('the calls that reach the shared copy', () => {
  it('fetches, and gets back where the branch now stands', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ahead: 3, behind: 0 }));

    const where = await api.git.fetch(REPO);

    expect(theCall()).toEqual({ url: '/api/git/fetch', method: 'POST', body: { path: REPO } });
    expect(where).toEqual({ ahead: 3, behind: 0 });
  });

  it('pulls', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true, output: 'Already up to date.' }));

    const said = await api.git.pull(REPO);

    expect(theCall()).toEqual({ url: '/api/git/pull', method: 'POST', body: { path: REPO } });
    expect(said.output).toBe('Already up to date.');
  });

  it('pushes, and can ask for an upstream for a branch that has none', async () => {
    mockFetch.mockResolvedValue(mockResponse({ ok: true, output: '' }));

    await api.git.push(REPO, true);

    expect(theCall()).toEqual({
      url: '/api/git/push',
      method: 'POST',
      body: { path: REPO, setUpstream: true },
    });
  });
});

describe('what git said when it refused', () => {
  it("reaches the caller in git's own words", async () => {
    const stderr =
      'To github.com:org/repo.git\n ! [rejected]        main -> main (non-fast-forward)\n' +
      "error: failed to push some refs to 'github.com:org/repo.git'";
    mockFetch.mockResolvedValue(mockResponse({ error: stderr }, 500));

    await expect(api.git.push(REPO)).rejects.toThrow(/non-fast-forward/);
  });
});

describe('what was said when the request never reached git', () => {
  /**
   * A request the server turns away before a handler runs — a half-sent body,
   * a body with no `path` in it, the wrong content type — used to arrive as the
   * framework's plain text, so the caller fell back to the status line and the
   * reader was shown "Unprocessable Entity" and nothing about why. The server
   * now answers those in the same `{ error }` shape as everything else
   * (bw-8dp8.8); this is the caller's half of that, and it must read the reason
   * out rather than the status line.
   */
  it('surfaces the reason, not the bare status line', async () => {
    const reason =
      'Failed to deserialize the JSON body into the target type: missing field `path` at line 1 column 2';
    mockFetch.mockResolvedValue(mockResponse({ error: reason }, 422, 'Unprocessable Entity'));

    const refused = await api.git.commit(REPO, 'a message').catch((e: Error) => e);

    expect(String(refused)).toContain('missing field `path`');
    expect(String(refused)).not.toContain('Unprocessable Entity');
  });

  it('surfaces a body the server could not read at all', async () => {
    const reason = 'Failed to parse the request body as JSON: EOF while parsing an object';
    mockFetch.mockResolvedValue(mockResponse({ error: reason }, 400, 'Bad Request'));

    const refused = await api.git.stage(REPO, ['a.ts']).catch((e: Error) => e);

    expect(String(refused)).toContain('Failed to parse the request body as JSON');
    expect(String(refused)).not.toContain('Bad Request');
  });

  /**
   * A refusal reaches the caller whole (bw-k778.4). The sentence is what most
   * of the app reads and it must not move; the status and the body underneath
   * it are what let one screen tell a locked SSH key apart from every other
   * way a push can fail.
   */
  describe('what a refusal carries', () => {
    it('still reads exactly as it always has', async () => {
      mockFetch.mockResolvedValue(mockResponse({ error: 'it went wrong' }, 500, 'Server Error'));

      const refused = await api.git.push(REPO).catch((e: Error) => e);

      expect((refused as Error).message).toBe('API error: 500 it went wrong');
    });

    it('carries the status and the body the server responded with', async () => {
      const denied = 'git@github.com: Permission denied (publickey).';
      mockFetch.mockResolvedValue(
        mockResponse({ error: denied, needsPassphrase: true }, 401, 'Unauthorized'),
      );

      const refused = await api.git.push(REPO).catch((e: unknown) => e);

      expect(refused).toBeInstanceOf(api.ApiError);
      expect((refused as api.ApiError).status).toBe(401);
      expect((refused as api.ApiError).body).toEqual({ error: denied, needsPassphrase: true });
      // The sentence is still git's own, and still leads.
      expect((refused as Error).message).toBe(`API error: 401 ${denied}`);
    });

    it('is still thrown when the server said nothing a caller can parse', async () => {
      mockFetch.mockResolvedValue({
        ok: false,
        status: 502,
        statusText: 'Bad Gateway',
        headers: new Headers(),
        json: () => Promise.reject(new Error('not JSON')),
      } as unknown as Response);

      const refused = await api.git.push(REPO).catch((e: unknown) => e);

      expect(refused).toBeInstanceOf(api.ApiError);
      expect((refused as api.ApiError).status).toBe(502);
      expect((refused as api.ApiError).body).toBeUndefined();
      expect((refused as Error).message).toBe('API error: 502 Bad Gateway');
    });
  });
});
