/** How the pages of Sift arrange what they know, so that nothing is squeezed into the next line. */
import { cleanup, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { claim, creator, evidence, topic, video } from '@/sift/__tests__/fixtures';
import type { Creator, Video } from '@/sift/api';
import { Claims, Score, Sources } from '@/sift/details';
import { Named } from '@/sift/fields';
import { Player } from '@/sift/player/player';
import { EnabledSettings } from '@/sift/settings-enabled';
import { SiftWindow } from '@/sift/window';
import { CRITERIA } from '@/sift/words';

vi.mock('next/navigation', () => ({
  usePathname: () => location.pathname,
  useSearchParams: () => new URLSearchParams(location.search),
  useRouter: () => ({ back: () => history.back(), push: () => {}, replace: () => {} }),
}));

let shown: Video;
let known: Creator & { average: number };
beforeEach(() => {
  shown = video;
  known = creator;
  // jsdom has no size, and a list draws only what fits.
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(600);
  // jsdom has no layout, so it has nothing to scroll.
  Element.prototype.scrollTo = () => {};
  vi.stubGlobal('matchMedia', (media: string) => ({ media, matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {});
  vi.stubGlobal('fetch', async (address: string) => {
    const { pathname } = new URL(address, location.href);
    if (pathname === '/api/settings/sift/enabled') return Response.json({ enabled: true, error: null });
    if (pathname === '/api/sift/creators') return Response.json({ items: [{ ...known, videos: [] }], total: 1, average: known.average });
    if (pathname.startsWith('/api/sift/creators/')) return Response.json(known);
    if (pathname === '/api/sift/settings') {
      const criteria = Object.fromEntries(Object.keys(CRITERIA).map((name) => [name, { low: -10, high: 10 }]));
      return Response.json({ criteria, defaults: criteria, custom: [] });
    }
    if (pathname === '/api/sift/topics') return Response.json([topic]);
    if (pathname === '/api/sift/videos') return Response.json({ items: [shown], total: 1 });
    if (pathname.startsWith('/api/sift/videos/') && decodeURIComponent(pathname).endsWith(video.id)) return Response.json(shown);
    return new Promise<Response>(() => {});
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  history.replaceState(null, '', '/');
});

async function openPage(address: string) {
  history.replaceState(null, '', address);
  render(<SiftWindow>{null}</SiftWindow>);
}
async function openVideo() {
  await openPage(`/sift/video?id=${video.id}`);
  return (await screen.findByRole('heading', { name: shown.title! }, { timeout: 4000 })).closest('header')!;
}
const icons = (part: Element) => part.querySelectorAll('svg').length;

it('video header: every detail is an item with an icon, and none is a sentence with a comma', async () => {
  const header = await openVideo();
  const facts = within(within(header).getByRole('list', { name: 'Video details' })).getAllByRole('listitem');
  expect(facts.map((fact) => fact.textContent)).toEqual(['YouTube', expect.stringMatching(/ago$/), expect.stringMatching(/^12/), 'Economy']);
  for (const fact of facts) expect(icons(fact), `${fact.textContent} has an icon`).toBe(1);
  expect(header.textContent).not.toContain(',');
});

it('video header: the creator’s reputation is a number with an icon and a full name for screen readers', async () => {
  const header = await openVideo();
  const reputation = within(header).getByLabelText('Creator reputation 79 from 2 scored videos');
  expect(reputation).toHaveTextContent(/^79$/);
  expect(icons(reputation)).toBe(1);
});

it('video actions: the marks and the panels are two groups that do not wrap', async () => {
  await openVideo();
  const marks = screen.getByRole('group', { name: 'Video actions' });
  const panels = screen.getByRole('group', { name: 'Panels' });
  expect(within(marks).getAllByRole('button').map((one) => one.getAttribute('aria-label') ?? one.textContent)).toEqual(['Like', 'Dislike', 'Save', 'Watched']);
  expect(within(marks).getByRole('link', { name: 'Open on YouTube' })).toBeInTheDocument();
  expect(within(panels).getAllByRole('button').map((one) => one.textContent)).toEqual(['Chat', 'Transcript']);
  for (const group of [marks, panels]) expect(group).not.toHaveClass('flex-wrap');
});

it('verdict: claims that are not checked are one count, not three with the same icon', async () => {
  await openVideo();
  const claims = screen.getByRole('button', { name: /not checked/ });
  expect(claims).toHaveTextContent(/4 not checked/);
  expect(icons(claims)).toBe(1);
});

const allFolds = () => screen.getByRole('button', { name: 'Expand all' });

it('claims: Expand all stays beside the counts, and the counts wrap by themselves', () => {
  render(<Claims player={new Player()} claims={video.claims} checked={false} onSeek={() => {}} />);
  expect(allFolds().parentElement).not.toHaveClass('flex-wrap');
  expect(allFolds().parentElement).not.toHaveTextContent('Claims not checked yet');
  expect(screen.getByText('Claims not checked yet')).toBeInTheDocument();
});

it('claims: the time, the text and the dividers begin at the edge of the page', () => {
  render(<Claims player={new Player()} claims={video.claims} checked={false} onSeek={() => {}} />);
  for (const row of screen.getAllByRole('listitem')) expect(row.className, 'a divider with round ends').not.toMatch(/(^|\s)rounded/);
  expect(screen.getAllByRole('button', { name: '0:01' })[0].parentElement).not.toHaveClass('justify-end');
});

it('sources: Primary source is always in the line below the name', () => {
  render(<Sources video={video} />);
  const badge = screen.getByText('Primary source');
  const line = screen.getByText(/Original document/).closest('[data-line]');
  expect(line).toContainElement(badge);
  expect(screen.getByText('Statistics office').parentElement).not.toContainElement(badge);
});

it('sources: the number of primary sources has an icon and no colon', () => {
  render(<Sources video={video} />);
  const many = screen.getByText('1 of 2 primary sources');
  expect(icons(many.closest('[data-count]')!)).toBe(1);
});

it('web check: the second line of a link’s title begins under the first', () => {
  const checked = claim('Prices rose', 'strong', { check: { verdict: 'confirmed', finding: 'The table shows it', links: [evidence('A survey of prices in twelve parts', true)] } });
  render(<Claims player={new Player()} claims={[checked]} checked onSeek={() => {}} />);
  const row = screen.getByRole('button', { name: /Prices rose/ });
  row.click();
  return screen.findByRole('link', { name: 'A survey of prices in twelve parts' }).then((link) => {
    expect(link.querySelector('svg')).not.toHaveClass('inline');
    expect(link).toHaveClass('flex');
  });
});

it('creator page: the header has room below it and an icon for each detail', async () => {
  await openPage(`/sift?view=creators&creator=${encodeURIComponent(creator.key)}`);
  const header = (await screen.findByRole('heading', { name: creator.name! }, { timeout: 4000 })).closest('header')!;
  expect(header.className).toMatch(/(^|\s)(pb|py)-4/);
  const facts = within(within(header).getByRole('list', { name: 'Creator details' })).getAllByRole('listitem');
  expect(facts.map((fact) => fact.textContent)).toEqual(['YouTube', '2 scored videos']);
  for (const fact of facts) expect(icons(fact)).toBe(1);
});

it('reputation: a creator’s card and page show it as a coloured ring with an icon, not as a bar', async () => {
  await openPage('/sift?view=creators');
  const card = await screen.findByRole('link', { name: /Village Economics/ }, { timeout: 4000 });
  const page = async () => (await screen.findByRole('heading', { name: creator.name! }, { timeout: 4000 })).closest('header')!;
  const same = (part: HTMLElement) => {
    const ring = within(part).getByRole('img', { name: 'Reputation 79 of 100' });
    expect(ring).toHaveTextContent(/^79$/);
    expect(ring.querySelector('.text-success circle'), 'coloured like a score').not.toBeNull();
    expect(within(part).getByText('Above-average reputation').parentElement!.querySelector('.lucide-award')).not.toBeNull();
    expect(part.querySelector('[style*="width"]'), 'no bar').toBeNull();
  };
  same(card);
  cleanup();
  await openPage(`/sift?view=creators&creator=${encodeURIComponent(creator.key)}`);
  same(await page());
});

it('reputation: the ring is empty for a creator without one', async () => {
  known = { ...creator, reputation: null };
  await openPage(`/sift?view=creators&creator=${encodeURIComponent(creator.key)}`);
  const header = (await screen.findByRole('heading', { name: creator.name! }, { timeout: 4000 })).closest('header')!;
  expect(within(header).getByText('No reputation yet').parentElement!.querySelector('.lucide-award')).not.toBeNull();
  expect(within(header).queryByRole('img', { name: /^Reputation/ })).toBeNull();
});

it('progress: a translation is a ring with its percentage, not a bar', async () => {
  shown = { ...video, language: 'zh', subtitleStatus: 'translating' };
  await openVideo();
  const ring = await screen.findByRole('progressbar', { name: 'Translation' });
  expect(icons(ring)).toBe(1);
  expect(ring.querySelector('[style*="width"], .progress-sweep')).toBeNull();
});

/** What an icon shows, by the name its library gives it. */
const pictured = (part: Element) => part.querySelector('svg')?.getAttribute('class')?.match(/lucide-[a-z0-9-]+/)?.[0];

it('icons: a criterion has the same icon in the score and in the settings, and none stands for two', async () => {
  const names = Object.keys(CRITERIA);
  render(<Score video={{ ...video, score: 60, criteria: names.map((name) => ({ name, points: 3, level: null })) }} onSeek={() => {}} />);
  const inScore = names.map((name) => pictured(screen.getByText(CRITERIA[name]).closest('tr')!));
  expect(inScore).not.toContain(undefined);
  expect(new Set(inScore).size).toBe(names.length);
  cleanup();
  render(<EnabledSettings tab="points" oldApp={false} />);
  await screen.findByRole('group', { name: CRITERIA[names[0]] }, { timeout: 4000 });
  expect(names.map((name) => pictured(screen.getByRole('group', { name: CRITERIA[name] })))).toEqual(inScore);
});

it('icons: a settings row of Sift that is not a switch has an icon, too', () => {
  render(<Named name="YouTube account"><span>Not connected</span></Named>);
  expect(icons(screen.getByRole('group', { name: 'YouTube account' }))).toBe(1);
});

it('topics: every detail has an icon, none is a list with commas, and every button has an icon', async () => {
  await openPage('/sift?view=topics');
  const card = (await screen.findByRole('heading', { name: 'Economy' }, { timeout: 4000 })).closest('article')!;
  const facts = within(within(card).getByRole('list', { name: 'Topic details' })).getAllByRole('listitem');
  expect(facts.map((fact) => fact.textContent)).toEqual(['12 scored videos', '3 queued', '1 subject', '1 search phrase', expect.stringMatching(/^Last search/)]);
  for (const fact of facts) expect(icons(fact), `${fact.textContent} has an icon`).toBe(1);
  for (const name of ['Show subjects', 'Edit', 'Delete']) expect(icons(within(card).getByRole('button', { name })), `${name} has an icon`).toBe(1);
});

it('long text: a long creator and topic name are truncated and do not push the details out', async () => {
  shown = { ...video, channel: 'Village'.repeat(20), topic: 'Economy'.repeat(20) };
  const header = await openVideo();
  expect(within(header).getByText('Economy'.repeat(20))).toHaveClass('truncate');
  expect(within(header).getByLabelText(/^Creator reputation/)).toHaveClass('shrink-0');
});

it('settings: the state of an account and its button wrap as one group', () => {
  render(<Named name="YouTube account" description="Used only when you open a video"><span>Not connected</span><button type="button">Connect</button></Named>);
  // The state and the button of an account are one group, which wraps as a whole.
  expect(screen.getByText('Not connected').parentElement).toBe(screen.getByRole('button', { name: 'Connect' }).parentElement);
  expect(screen.getByText('Not connected').parentElement).not.toHaveAttribute('role', 'group');
});
