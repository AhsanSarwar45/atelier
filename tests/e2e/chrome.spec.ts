import { mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * The chrome around the work: the bar's own controls, and the scrollbars.
 *
 * Two things are asserted here. The way out to settings is a control ON the
 * first bar — a child of it, centred on its row, inside its padding — and not a
 * button floated over the corner of the window, which is what it used to be.
 * And the scrollbars are the app's own: a 10px rail drawing a 6px thumb, no track, at a
 * quarter of the theme's muted ink.
 *
 * ⚠ The rail's WIDTH IN PIXELS is only there to read in a browser with a real
 * window. Headless chromium draws overlay rails — they take no room
 * (offsetWidth - clientWidth is 0) and never appear in a screenshot — under
 * every launch flag tried. So the width is measured when the run has it and the
 * rules are read when it does not, and `scripts/rail-in-a-real-window.mjs` is
 * the run that has it.
 *
 * The two ways of asking for a rail are exclusive, which is the thing these
 * cases exist to hold: Chrome and Safari draw `::-webkit-scrollbar…` and ignore
 * every one of those rules for any element whose `scrollbar-width` or
 * `scrollbar-color` is set, while Firefox draws only those two properties. A
 * well-meant `* { scrollbar-width: thin }` therefore takes Chrome's hairline
 * away and hands back a 10px default — so the absence of those properties
 * outside the Firefox-only block is asserted, not just the presence of the
 * rules.
 *
 * Run: BEADS_E2E_URL=http://127.0.0.1:3031 BEADS_E2E_BACKEND=http://127.0.0.1:3008 \
 *      npx playwright test tests/e2e/chrome.spec.ts
 */

/** The project made for an instance that has none, as a run of scripts/workbench-e2e.sh starts with. */
let made: { id: string; folder: string } | null = null;

async function projectId(request: APIRequestContext): Promise<string> {
  if (process.env.BEADS_E2E_PROJECT) return process.env.BEADS_E2E_PROJECT;
  const api = process.env.BEADS_E2E_BACKEND ?? '';
  const projects = (await (await request.get(`${api}/api/projects`)).json()) as { id: string }[];
  if (projects.length) return projects[0].id;
  if (!made) {
    const folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-chrome-')));
    const answer = await request.post(`${api}/api/projects`, { data: { name: 'Chrome', path: folder } });
    expect(answer.status(), await answer.text()).toBe(201);
    made = { id: ((await answer.json()) as { id: string }).id, folder };
  }
  return made.id;
}

/**
 * Where the gear sits, measured against the bar and against the bar's OWN
 * controls.
 *
 * The row is taken from the back arrow, the project's name and the menu beside
 * it, not from the middle of the bar: a theme with a heavier bottom border sits
 * every control a pixel or two above that middle, and the claim is that the gear
 * is one of them.
 */
async function gearOnBar(page: Page) {
  return page.locator('a[aria-label="Settings"]').evaluate((el) => {
    const barEl = document.querySelector('[data-testid="project-bar"]')!;
    const centre = (n: Element) => {
      const r = n.getBoundingClientRect();
      return r.y + r.height / 2;
    };
    const others = [...barEl.querySelectorAll('a,button,h1,span')]
      .filter((n) => n !== el && !n.contains(el) && n.getBoundingClientRect().height > 0)
      .map(centre);
    const b = barEl.getBoundingClientRect();
    return {
      inBar: barEl.contains(el),
      position: getComputedStyle(el).position,
      theme: document.documentElement.getAttribute('data-theme'),
      /** How far the gear is off the row its neighbours sit on. */
      offRow: others.length ? Math.max(...others.map((c) => Math.abs(centre(el) - c))) : Math.abs(centre(el) - (b.y + b.height / 2)),
      neighbours: others.length,
      gearRight: el.getBoundingClientRect().right,
      barRight: b.right,
      barPadRight: parseFloat(getComputedStyle(barEl).paddingRight),
      gearInk: getComputedStyle(el).color,
    };
  });
}

/** Every rule in every stylesheet the page loaded, as one piece of text. */
async function styleText(page: Page): Promise<string> {
  return page.evaluate(() =>
    [...document.styleSheets]
      .flatMap((sheet) => {
        try {
          return [...sheet.cssRules].map((rule) => rule.cssText);
        } catch {
          // A sheet from another origin cannot be read; this app serves its own.
          return [];
        }
      })
      .join('\n'),
  );
}

/**
 * The colour a theme's own block SPELLS OUT for third-level text, resolved to
 * the rgb() a browser reports.
 *
 * Read out of the stylesheet rule, not off the live document: the computed
 * value falls back silently when a theme declares nothing, so comparing the
 * gear against the computed value would agree with itself and pass on a theme
 * that inks nothing. Reading the declaration means a theme that stops spelling
 * the colour out fails here, which is the fault this guards.
 */
async function inkThemeSpellsOut(page: Page, theme: string | null): Promise<string | null> {
  return page.evaluate((wanted) => {
    const want = wanted ? `html[data-theme="${wanted}"]` : ':root';
    let spelt: string | null = null;
    for (const sheet of document.styleSheets) {
      let rules: CSSRule[];
      try {
        rules = [...sheet.cssRules];
      } catch {
        continue;
      }
      const walk = (list: CSSRule[]) => {
        for (const rule of list) {
          const inner = (rule as CSSGroupingRule).cssRules;
          if (inner) walk([...inner]);
          const style = (rule as CSSStyleRule).style;
          const selector = (rule as CSSStyleRule).selectorText;
          if (!style || selector !== want) continue;
          const value = style.getPropertyValue('--text-tertiary').trim();
          if (value) spelt = value;
        }
      };
      walk(rules);
    }
    if (!spelt) return null;
    const probe = document.createElement('span');
    probe.style.color = `hsl(${spelt})`;
    document.body.appendChild(probe);
    const rgb = getComputedStyle(probe).color;
    probe.remove();
    return rgb;
  }, theme);
}

/** Every skin the app ships, and no skin at all. */
const THEMES = [
  null,
  'glassmorphism',
  'neo-brutalist',
  'linear-minimal',
  'soft-light',
  'notion-warm',
  'github-clean',
  'catppuccin-latte',
  'catppuccin-frappe',
  'catppuccin-macchiato',
  'catppuccin-mocha',
] as const;

test.describe('chrome', () => {
  // One at a time. Every case here drives the same preview, and a screen does
  // not finish drawing while four other cases are loading it — the rail case
  // then reads a screen with no pane on it and fails for a reason that has
  // nothing to do with rails.
  test.describe.configure({ mode: 'serial' });

  test.afterAll(async ({ request }) => {
    if (!made) return;
    await request.delete(`${process.env.BEADS_E2E_BACKEND ?? ''}/api/projects/${made.id}`);
    rmSync(made.folder, { recursive: true, force: true });
    made = null;
  });

  test('the way out to settings is a control on the first bar, not floating over the screen', async ({
    page,
    request,
  }) => {
    const id = await projectId(request);

    for (const [where, url] of [
      ['the project list', '/'],
      ['the task list', `/project?id=${id}&tab=tasks`],
    ] as const) {
      await page.goto(url);
      const bar = page.getByTestId('project-bar');
      await expect(bar).toBeVisible({ timeout: 30_000 });

      const gear = page.locator('a[aria-label="Settings"]');
      await expect(gear, `${where} has no way out to settings`).toBeVisible();

      const geometry = await gearOnBar(page);

      expect(geometry.inBar, `${where}: the gear is not inside the bar`).toBe(true);
      // A control taken out of the flow is the fault this case exists for: it
      // reads as belonging to no screen and lands off the bar's own row.
      expect(geometry.position, `${where}: the gear is taken out of the flow`).not.toBe('fixed');
      expect(geometry.position, `${where}: the gear is taken out of the flow`).not.toBe('absolute');
      expect(geometry.offRow, `${where}: the gear is off the row the bar's own controls sit on`).toBeLessThanOrEqual(1);
      // Inside the bar's padding, and at the end of it: the last thing on the row.
      expect(geometry.gearRight, `${where}: the gear overruns the bar's padding`).toBeLessThanOrEqual(
        geometry.barRight - geometry.barPadRight + 1,
      );
      expect(geometry.gearRight, `${where}: the gear is not at the end of the bar`).toBeGreaterThan(
        geometry.barRight - geometry.barPadRight - 40,
      );
    }
  });

  // A theme is free to give the bar a heavier border or its own type, and both
  // move the row the controls sit on. The gear has to move with them: it is one
  // of the bar's controls now, not a thing parked near it.
  for (const theme of ['catppuccin-latte', 'neo-brutalist'] as const) {
    test(`the gear keeps the bar's row under the ${theme} theme`, async ({ page, request }) => {
      const id = await projectId(request);
      await page.addInitScript((t) => localStorage.setItem('beads-theme', t), theme);
      await page.goto(`/project?id=${id}&tab=tasks`);
      await expect(page.getByTestId('project-bar')).toBeVisible({ timeout: 30_000 });
      await expect(page.locator('a[aria-label="Settings"]')).toBeVisible();

      const geometry = await gearOnBar(page);
      expect(geometry.theme, 'the theme did not take').toBe(theme);
      expect(geometry.inBar).toBe(true);
      expect(geometry.offRow, `${theme}: the gear is off the row the bar's own controls sit on`).toBeLessThanOrEqual(1);
      // The gear's own ink is the one this theme spells out, read off its own
      // block: a theme that stops spelling it out, or a gear painted any other
      // colour, fails here.
      const spelt = await inkThemeSpellsOut(page, theme);
      expect(spelt, `${theme} spells out no colour for third-level text`).not.toBeNull();
      expect(geometry.gearInk, `${theme}: the gear is not the ink the theme spells out`).toBe(spelt);
    });
  }

  /**
   * Every theme, not a sample: the gear is inked from the app's own text scale,
   * which all eleven spell out. The button's quiet variants are written in the
   * borrowed vocabulary (`muted-foreground`, `accent-foreground`) that three of
   * the themes never define, and on those three a control wearing one silently
   * falls back to a fixed palette. Nothing on screen says so — which is why this
   * is checked by reading the ink against the theme's own value rather than by
   * looking at it.
   */
  test('the gear is inked by every one of the eleven themes, not by a fallback', async ({ page, request }) => {
    // Eleven loads of the task list, against a preview four other cases are using.
    test.slow();
    const id = await projectId(request);
    const themes = THEMES;

    await page.goto(`/project?id=${id}&tab=tasks`);
    await expect(page.getByTestId('project-bar')).toBeVisible({ timeout: 30_000 });

    const off: string[] = [];
    for (const theme of themes) {
      // The theme is picked up on load, so it is stored and the screen reloaded
      // rather than poked onto the document: the ink is read the way a reader
      // gets it, not the way a script can force it.
      await page.evaluate((t) => {
        if (t) localStorage.setItem('beads-theme', t);
        else localStorage.removeItem('beads-theme');
      }, theme);
      await page.reload();
      await expect(page.getByTestId('project-bar')).toBeVisible({ timeout: 30_000 });
      await expect(page.locator('a[aria-label="Settings"]')).toBeVisible();

      const wanted = await inkThemeSpellsOut(page, theme);
      const ink = await page.locator('a[aria-label="Settings"]').evaluate((el) => ({
        theme: document.documentElement.dataset.theme ?? '(default)',
        got: getComputedStyle(el).color,
      }));

      if (wanted === null) off.push(`${ink.theme}: spells out no colour for third-level text`);
      else if (ink.got !== wanted) off.push(`${ink.theme}: gear ${ink.got}, theme ${wanted}`);
    }

    expect(off, `themes the gear does not take its ink from: ${off.join('; ')}`).toHaveLength(0);
  });

  /**
   * Drawn strongly enough to be found, on every skin.
   *
   * Two ways this went wrong and neither shows up in a colour comparison: the
   * button style dims any icon inside it to 60%, and a share of the quiet
   * ink that reads clearly over this app's darkest pane is a step of about six
   * percent over a pale one. So the bar's controls and the rail are measured
   * against what is actually behind them, in every skin.
   */
  test('the bar’s controls and the rail keep their distance from what is behind them, in every theme', async ({
    page,
    request,
  }) => {
    // Eleven loads of the task list, against a preview four other cases are using.
    test.slow();
    const id = await projectId(request);
    const themes = THEMES;

    await page.goto(`/project?id=${id}&tab=tasks`);
    await expect(page.getByTestId('project-bar')).toBeVisible({ timeout: 30_000 });

    const weak: string[] = [];
    for (const theme of themes) {
      await page.evaluate((t) => {
        if (t) localStorage.setItem('beads-theme', t);
        else localStorage.removeItem('beads-theme');
      }, theme);
      await page.reload();
      await expect(page.getByTestId('project-bar')).toBeVisible({ timeout: 30_000 });
      await expect(page.locator('a[aria-label="Settings"]')).toBeVisible();

      const read = await page.evaluate(() => {
        const num = (c: string) => c.match(/[\d.]+/g)!.map(Number);
        const lum = ([r, g, b]: number[]) => {
          const f = (c: number) => {
            const x = c / 255;
            return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
          };
          return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
        };
        const ratio = (a: number[], b: number[]) => {
          const [x, y] = [lum(a), lum(b)];
          return +(((Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)).toFixed(2));
        };
        /** The first ancestor that actually paints, which is what you see behind. */
        const behind = (el: Element) => {
          for (let n: Element | null = el; n; n = n.parentElement) {
            const bg = num(getComputedStyle(n).backgroundColor);
            if ((bg.length > 3 ? bg[3] : 1) > 0.99) return bg.slice(0, 3);
          }
          return [0, 0, 0];
        };
        /** Ink as drawn: the button dims the icon inside it, so opacity counts. */
        const drawn = (el: Element) => {
          const ink = num(getComputedStyle(el).color).slice(0, 3);
          const o = Number(getComputedStyle(el.querySelector('svg') ?? el).opacity);
          const bg = behind(el);
          return ratio(
            ink.map((c, i) => Math.round(c * o + bg[i] * (1 - o))),
            bg,
          );
        };
        const bar = document.querySelector('[data-testid="project-bar"]')!;
        const probe = document.createElement('span');
        probe.style.color = `hsl(${getComputedStyle(document.documentElement).getPropertyValue('--text-muted').trim()})`;
        document.body.appendChild(probe);
        const muted = num(getComputedStyle(probe).color).slice(0, 3);
        probe.remove();
        const pane = document.querySelector('[data-testid="tasks-tab"]') ?? document.body;
        const paneBg = behind(pane);
        const share = Number(getComputedStyle(document.documentElement).getPropertyValue('--rail-strength').trim() || 0.25);
        return {
          theme: document.documentElement.dataset.theme ?? '(default)',
          gear: drawn(document.querySelector('a[aria-label="Settings"]')!),
          back: drawn(bar.querySelector('a[href="/"]')!),
          rail: ratio(
            muted.map((c, i) => Math.round(c * share + paneBg[i] * (1 - share))),
            paneBg,
          ),
        };
      });

      // A control has to be drawn at 3:1 to be a control. The rail is quiet on
      // purpose — the manager asked for that twice — but it still has to be a
      // step away from its pane rather than a shade of it.
      if (read.gear < 3) weak.push(`${read.theme}: the gear is ${read.gear} against the bar`);
      if (read.back < 3) weak.push(`${read.theme}: the back arrow is ${read.back} against the bar`);
      if (read.rail < 1.35) weak.push(`${read.theme}: the rail is ${read.rail} against its pane`);
    }

    expect(weak, `drawn too faintly to be found: ${weak.join('; ')}`).toHaveLength(0);
  });

  test('every pane that scrolls gets the app’s hairline, and nothing switches it off', async ({ page, request }) => {
    // The chat list has to finish drawing before there is a pane to read, and
    // the preview these run against is compiling while four other cases drive it.
    test.slow();
    const id = await projectId(request);
    await page.goto(`/project?id=${id}&tab=chat`);
    await expect(page.getByTestId('project-bar')).toBeVisible({ timeout: 30_000 });
    // The list has to have something in it, or there is no pane to read.
    if (made) {
      const chat = (index: number) => ({ sessionId: `chrome-${index}`, externalId: `chrome-${index}`, provider: 'claude', title: `Chat ${index}`, name: `Chat ${index}`, state: 'idle', origin: 'app', projectId: id, folder: null, branch: null, lastActiveAt: new Date(0).toISOString(), cwdHint: made!.folder, runningElsewhere: false, externalSession: null });
      await page.route(/\/api\/workbench\/restore(?:\?.*)?$/, (route) => route.fulfill({ json: Array.from({ length: 60 }, (_, index) => chat(index)) }));
      await page.reload();
    }
    await expect.poll(() => page.getByTestId('restore-row').count(), { timeout: 90_000 }).toBeGreaterThan(0);

    const rails = await page.evaluate(() => {
      const scrolls = [...document.querySelectorAll('*')].filter((e) => {
        const s = getComputedStyle(e);
        return (
          (/(auto|scroll)/.test(s.overflowY) && e.scrollHeight > e.clientHeight + 4) ||
          (/(auto|scroll)/.test(s.overflowX) && e.scrollWidth > e.clientWidth + 4)
        );
      });
      return {
        knowsRailParts: CSS.supports('selector(::-webkit-scrollbar)') && !CSS.supports('(-moz-orient: inline)'),
        documentWidth: getComputedStyle(document.documentElement).scrollbarWidth,
        panes: scrolls.map((e) => {
          const s = getComputedStyle(e);
          return {
            what: e.getAttribute('data-testid') ?? e.tagName.toLowerCase(),
            across: e.offsetWidth - e.clientWidth,
            down: e.offsetHeight - e.clientHeight,
            width: s.scrollbarWidth,
            color: s.scrollbarColor,
          };
        }),
      };
    });

    // A screen with nothing overflowing proves nothing about rails.
    expect(rails.panes.length, 'no pane on this screen overflows, so there is no rail to read').toBeGreaterThan(0);

    if (rails.knowsRailParts) {
      // Chrome and Safari: the rail parts draw, and they only draw while
      // neither property is set. A pane whose properties are set has silently
      // gone back to the browser's own 10px — which is what shipped once.
      const switchedOff = rails.panes.filter((r) => r.width !== 'auto' || r.color !== 'auto');
      expect(
        switchedOff,
        `panes whose rail parts are switched off by the two properties: ${JSON.stringify(switchedOff.slice(0, 4))}`,
      ).toHaveLength(0);
    } else {
      // Firefox: the properties are the only way, and the width does not
      // inherit — so every pane has to carry them, not just the document.
      //
      // Headless Firefox hides scrollbars wholesale: every element, the
      // document included, reports `none` however the page asks. Measured in a
      // Firefox with a real window on the same build, every pane reports
      // `thin` — so a run where even the document says `none` is a run whose
      // browser took the rails away, and the width is not evidence in it. The
      // colour is: headless Firefox still reports the theme's ink.
      const railsHidden = rails.panes.every((r) => r.width === 'none') && rails.documentWidth === 'none';
      if (!railsHidden) {
        const fat = rails.panes.filter((r) => r.width !== 'thin');
        expect(fat, `panes left at the browser's own rail: ${JSON.stringify(fat.slice(0, 4))}`).toHaveLength(0);
      }
      const wrongInk = rails.panes.filter((r) => !/rgba?\(.+\)\s+rgba\([^)]*,\s*0\)/.test(r.color));
      expect(wrongInk, `panes not in the theme's ink: ${JSON.stringify(wrongInk.slice(0, 4))}`).toHaveLength(0);
    }

    // Where the run has real rails, the hairline is measured rather than
    // inferred. Overlay rails report 0 and are simply not evidence.
    const measured = rails.panes.filter((r) => r.across > 0 || r.down > 0);
    for (const r of measured) {
      expect(Math.max(r.across, r.down), `${r.what} draws a rail wider than a hairline`).toBeLessThanOrEqual(10);
    }

    // And the rules themselves, which is all a windowless run can see.
    const css = await styleText(page);
    const rail = /::-webkit-scrollbar\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
    expect(rail, 'the rail parts do not ask for a hairline').toMatch(/width:\s*10px/);
    expect(rail, 'the sideways rail is not the same hairline').toMatch(/height:\s*10px/);
    const track = /::-webkit-scrollbar-track[^{]*\{([^}]*)\}/.exec(css)?.[1] ?? '';
    expect(track, 'the rail draws a track behind the thumb').toMatch(/transparent|rgba\(0,\s*0,\s*0,\s*0\)/);
    const thumb = /::-webkit-scrollbar-thumb\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
    // A quarter strength or fainter: the manager's own word for it was 'present'.
    const alpha = Number(/\/\s*(0?\.\d+)\s*\)/.exec(thumb)?.[1] ?? /,\s*(0?\.\d+)\s*\)/.exec(thumb)?.[1] ?? '1');
    expect(alpha, `the thumb is louder than a quarter of the theme's muted ink: ${thumb.trim()}`).toBeLessThanOrEqual(
      0.25,
    );
    // The properties exist for Firefox and must stay inside the Firefox-only @supports block: loose
    // in the stylesheet, they take the hairline away from Chrome and Safari.
    // `none` hides the scrollbar of one element on purpose, as its class says.
    const looseWidth = /(^|[^-])scrollbar-width\s*:(?!\s*none)/.test(css.replace(/@supports \(-moz-orient[^{]*\{[\s\S]*?\}\s*\}/g, ''));
    expect(looseWidth, 'scrollbar-width is set outside the Firefox-only block, which switches off the hairline').toBe(
      false,
    );
  });
});
