/**
 * What Sift's browser tests share: an empty Sift for each test, videos put
 * into it through the import from the old app, and the outside world's log.
 * Run them with scripts/sift-e2e.sh, which starts everything they need.
 */
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { expect, test as base, type APIRequestContext, type LaunchOptions, type Locator, type Page } from '@playwright/test';

/** Every test is silent, and a video may start without a click, as it may for a site in regular use. An error that a page throws fails its test. */
export const test = base.extend<object, { launchOptions: LaunchOptions }>({
  page: async ({ page }, use) => {
    const thrown: string[] = [];
    page.on('pageerror', (error) => thrown.push(error.stack ?? error.message));
    await use(page);
    expect(thrown, 'errors thrown by the page').toEqual([]);
  },
  launchOptions: [
    async ({ browserName }, use) =>
      use(
        browserName === 'firefox'
          ? { firefoxUserPrefs: { 'media.volume_scale': '0.0', 'media.autoplay.default': 0, 'media.autoplay.blocking_policy': 0 } }
          : { args: ['--mute-audio', '--autoplay-policy=no-user-gesture-required'] },
      ),
    { scope: 'worker' },
  ],
});
export { expect };

type Json = Record<string, unknown>;
type Logged = Json & { kind: string };
const RUN = process.env.WORKBENCH_E2E_RUN ?? '';
const WORLD = process.env.ATELIER_SIFT_TEST_SERVER ?? '';
const SCHEMA = join(__dirname, '../../../server/tests/fixtures/sift/old-app.sql');
export const SHOT = (name: string) => `tests/results/sift-${name}.png`;

/** Changes what the outside world answers. */
export async function world(state: Json): Promise<void> {
  await fetch(`${WORLD}/_state`, { method: 'POST', body: JSON.stringify(state) });
}

/** Every request the outside world received whose fields match `like`. */
export async function asked(like: Json): Promise<Logged[]> {
  const log = (await (await fetch(`${WORLD}/_log`)).json()) as Logged[];
  return log.filter((one) => Object.entries(like).every(([key, value]) => one[key] === value));
}

export class Api {
  constructor(private readonly request: APIRequestContext) {}

  async ask(method: string, path: string, data?: Json) {
    const answer = await this.request.fetch(path.startsWith('/') ? path : `/api/sift/${path}`, { method, data, timeout: 90_000 });
    const text = await answer.text();
    expect(answer.ok(), `${method} ${path}: ${answer.status()} ${text.slice(0, 400)}`).toBe(true);
    return text ? JSON.parse(text) : null;
  }
  get = (path: string) => this.ask('GET', path);
  post = (path: string, data: Json = {}) => this.ask('POST', path, data);
  put = (path: string, data: Json) => this.ask('PUT', path, data);
  patch = (path: string, data: Json) => this.ask('PATCH', path, data);
}

const daysAgo = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString().slice(0, 10);

/** A page that a web check opened. */
export const evidence = (title: string, more: Json = {}): Json => ({ title, url: 'https://example.com/found', type: 'data', shows: 'supports', basis: 'Counted by the statistics office in 2025', opened: true, ...more });

/** The analysis of a scored video, with every part that the video page shows. */
export function analysis(level: number, more: Json = {}): Json {
  const levels = Object.fromEntries(['sources', 'reasoning', 'firsthand', 'research', 'flow', 'insight', 'calm', 'title', 'visuals'].map((name) => [name, level]));
  return {
    ...levels, summary: 'Prices rose and fell.', verdict: 'Worth it for the data.', ai_evidence: [], ai_use: 'none', ai_confidence: 0,
    reasoning_note: 'Shows each step', relevance: 100, stance: 'none', stance_note: '', presentation: 'One person talks.',
    title_en: '', read: 100, speaker: 'An economist, paid by a university', checked: '2026-12-26', custom: {}, sound: { music: 0, effects: 0, clips: [] },
    sections: [{ at: 0, name: 'The rise', summary: 'Prices go up', worth: 80 }, { at: 9, name: 'The fall', summary: 'Prices go down', worth: 40 }],
    claims: [{ claim: 'Prices rose in spring', at: 1, kind: 'fact', support: 'partial', note: 'Shown', check: { verdict: 'confirmed', finding: 'The table shows it', links: [evidence('Price table')] } }],
    source_list: [{ name: 'Statistics office', type: 'document_or_data', used_for: 'facts' }],
    ...more,
  };
}

/** One row of the old app. `level` makes it a scored video. */
export interface Old extends Json { level?: number; analysis?: Json }

function oldApp(videos: Record<string, Old>): DatabaseSync {
  const folder = join(RUN, 'xdg/sift');
  mkdirSync(folder, { recursive: true });
  const db = new DatabaseSync(join(folder, 'sift.db'));
  db.exec(readFileSync(SCHEMA, 'utf8'));
  db.exec("INSERT INTO topics VALUES(1,'Economy','Prices and work',1,1766000000)");
  db.exec("INSERT INTO queries(topic_id,text,platform,angle,subject,runs,last_run) VALUES(1,'village shop day','youtube','field','Villages',3,1766700000)");
  // The import brings these settings: Sift searches nothing by itself.
  db.exec("INSERT INTO settings VALUES('interval_minutes','0')");
  const now = Date.now() / 1000;
  db.exec('BEGIN');
  for (const [id, { level, analysis: given, ...more }] of Object.entries(videos)) {
    const made = given ?? (level === undefined ? undefined : analysis(level));
    const row: Json = {
      id, platform: 'youtube', url: `https://www.youtube.com/watch?v=${id}`, topic_id: 1, title: `Video ${id}`, channel: `Channel of ${id}`, channel_id: `UC${id}`,
      duration: 30, published: daysAgo(5), views: 1000, thumb: `https://i.ytimg.com/vi/${id}/hqdefault.jpg`, status: 'queued', found: now - 7200, language: 'en',
      ...(made && { analysis: JSON.stringify(made), status: 'done', analysed: now - 3600, creator: `yt:UC${id}`,
        transcript: JSON.stringify([[0, 4, 'Prices rose in the spring.'], [4, 9, 'Then they fell again.'], [9, 14, 'Nobody expected that.']]) }),
      ...more,
    };
    const names = Object.keys(row);
    db.prepare(`INSERT INTO videos(${names.join(',')}) VALUES(${names.map(() => '?').join(',')})`).run(...(Object.values(row) as (string | number | null)[]));
  }
  db.exec('COMMIT');
  return db;
}

/** The old app's folder with `count` videos, of which one in 100 is scored. */
export function manyOldVideos(count: number): void {
  const db = oldApp({});
  const add = db.prepare(`INSERT INTO videos(id,platform,url,topic_id,title,channel,channel_id,creator,duration,published,views,status,priority,found,analysed,language,analysis,transcript)
    VALUES(?,'youtube','',1,?,?,?,?,600,?,?,?,?,?,?,'en',?,'[]')`);
  const [scored, now] = [JSON.stringify(analysis(60)), Math.round(Date.now() / 1000)];
  db.exec('BEGIN');
  for (let at = 0; at < count; at += 1) {
    const [done, creator] = [at % 100 === 0, `UC${at % 5000}`];
    add.run(`n${String(at).padStart(10, '0')}`, `Market number ${at}`, creator, creator, `yt:${creator}`, daysAgo(at % 900), at, done ? 'done' : 'queued', at % 100, now - at, done ? now - at : null, done ? scored : null);
  }
  db.exec('COMMIT');
  db.close();
}

/** The old app's folder with these videos, not imported yet. */
export function oldVideos(videos: Record<string, Old>): void {
  oldApp(videos).close();
}

/** Claims as Sift checks them. The import leaves out the checks of the old app, so these are written after it. */
function checkClaims(videos: Record<string, Old>): void {
  const db = new DatabaseSync(join(process.env.ATELIER_DATA_DIR!, 'sift/sift.db'), { timeout: 10_000 });
  for (const [id, { level, analysis: given }] of Object.entries(videos)) {
    const claims = ((given ?? (level === undefined ? {} : analysis(level))).claims ?? []) as Json[];
    if (!claims.some(({ check }) => check)) continue;
    db.prepare('UPDATE reading SET claims = ? WHERE video = ?').run(JSON.stringify(claims), `yt:${id}`);
    db.prepare('UPDATE video SET claims_checked = 1 WHERE id = ?').run(`yt:${id}`);
  }
  db.close();
}

/** Atelier as a new install has it: Sift disabled, without data, and nothing recorded. */
export async function untouched(request: APIRequestContext, state: Json = {}): Promise<Api> {
  test.skip(!WORLD || !RUN, 'run it with scripts/sift-e2e.sh');
  const api = new Api(request);
  await api.put('/api/settings/sift', { enabled: false });
  await api.ask('DELETE', '/api/settings/sift');
  rmSync(join(RUN, 'xdg/sift'), { recursive: true, force: true });
  const config = process.env.CLAUDE_CONFIG_DIR ?? '';
  expect(config.startsWith(RUN), 'the accounts are the test run’s own').toBe(true);
  writeFileSync(join(config, '.credentials.json'), JSON.stringify({ claudeAiOauth: { accessToken: 'stub', refreshToken: 'stub', expiresAt: 4102444800000, scopes: ['user:profile'], subscriptionType: 'max' } }));
  await fetch(`${WORLD}/_reset`, { method: 'POST' });
  await world(state);
  return api;
}

/** Sift enabled and ready, with these videos in it. Nothing is searched or scored by itself. */
export async function sift(request: APIRequestContext, videos: Record<string, Old> = {}, state: Json = {}): Promise<Api> {
  const api = await untouched(request, { videos: Object.fromEntries(Object.entries(videos).map(([id, one]) => [id, { duration: one.duration ?? 30, title: one.title ?? `Video ${id}`, ...(one.channel !== undefined && { channel: one.channel }) }])) });
  await world(state);
  await api.put('/api/settings/sift', { enabled: true });
  await expect.poll(async () => (await api.get('status')).install.state, { timeout: 30_000 }).toBe('ready');
  await api.put('settings', { paused: true, searchMinutes: 0, ai: { scoring: { provider: 'claude', model: 'opus', effort: 'high' } } });
  if (Object.keys(videos).length > 0) {
    oldVideos(videos);
    await api.post('import');
    checkClaims(videos);
  }
  return api;
}

export const cards = (page: Page) => page.getByTestId('video-card');
export const card = (page: Page, title: string) => cards(page).filter({ hasText: title });
export const player = (page: Page) => page.getByRole('region', { name: 'Video player' });
export const button = (within: Page | Locator, name: string | RegExp) => within.getByRole('button', { name, exact: typeof name === 'string' });

/** How much of a button on the image shows: they fade away, and stay there for a screen reader. */
export const shows = (on: Locator) => on.evaluate((node) => Number(getComputedStyle(node.parentElement!).opacity));

/** What the page reports as an error. Next.js keeps an empty alert of its own on every page. */
export const alert = (page: Page) => page.getByRole('alert').filter({ hasText: /\S/ });

/** Opens a video's page and waits until it plays. */
export async function watch(page: Page, id: string, more = ''): Promise<void> {
  await page.goto(`/sift/video?id=yt:${id}${more}`);
  await playing(page);
}

/** Playback's own time moves on. A player that is still loading has no element yet, or one that stands at 0. */
export async function playing(page: Page): Promise<void> {
  await expect.poll(() => page.evaluate(() => { const media = document.querySelector<HTMLMediaElement>('video, audio'); return !!media && !media.paused && media.playbackRate > 0 && media.readyState > 2; }), { timeout: 20_000, message: 'playback begins' }).toBe(true);
  const from = await time(page);
  await expect.poll(() => time(page), { timeout: 20_000, message: 'the video plays' }).toBeGreaterThan(from + 0.2);
}

export const time = (page: Page) => page.evaluate(() => document.querySelector<HTMLMediaElement>('video, audio')?.currentTime ?? -1);

/** Expects the playback position to reach `seconds`, give or take. */
export async function at(page: Page, seconds: number, off = 1.5): Promise<void> {
  await expect.poll(async () => Math.abs((await time(page)) - seconds) <= off, { timeout: 15_000, message: `playback is at ${seconds} s` }).toBe(true);
}

/** Holds playback, so that a test of the controls has a fixed position. */
export async function hold(page: Page): Promise<void> {
  await button(player(page), 'Pause').click();
  await expect(button(player(page), 'Play')).toBeVisible();
}

/** Nothing on the page is wider than the window, and nothing has a scrollbar for a few points that its content is too tall. */
export async function fits(page: Page, where: string): Promise<void> {
  const wide = await page.evaluate(() => {
    const scrolls = (part: Element | null): boolean => part !== null && (['auto', 'scroll'].includes(getComputedStyle(part).overflowX) || scrolls(part.parentElement));
    return [...document.querySelectorAll('body *')].filter((part) => part.getBoundingClientRect().right > window.innerWidth + 1 && part.getBoundingClientRect().width > 0 && !scrolls(part.parentElement)).map((part) => part.outerHTML.slice(0, 120));
  });
  expect(wide, `${where}: parts are cut off`).toEqual([]);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth), `${where}: the page scrolls sideways`).toBeLessThanOrEqual(0);
  const barely = await page.evaluate(() =>
    [...document.querySelectorAll('body *')]
      .filter((part) => part.scrollHeight > part.clientHeight && part.scrollHeight - part.clientHeight < 8 && part.clientHeight > 0 && ['auto', 'scroll'].includes(getComputedStyle(part).overflowY))
      .map((part) => part.outerHTML.slice(0, 160)),
  );
  expect(barely, `${where}: parts scroll up and down by a few points`).toEqual([]);
}
