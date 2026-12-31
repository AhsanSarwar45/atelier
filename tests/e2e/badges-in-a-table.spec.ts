import { mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Page } from '@playwright/test';
import autoprefixer from 'autoprefixer';
import { build } from 'esbuild';
import postcss from 'postcss';
import tailwindcss from 'tailwindcss';

/**
 * Link badges inside a Markdown table, measured in a real browser.
 *
 * The app's own `MarkdownBody` and stylesheet are bundled and mounted on an
 * empty page. Column widths come from layout, which jsdom does not compute,
 * and no server is involved in them. Run it with BEADS_E2E_URL set to an
 * address nothing listens on: the suite's global teardown deletes marked test
 * projects from whatever app that address names, and the default is the user's.
 */
const ROOT = process.cwd();
const SHOTS = process.env.BADGE_TABLE_SHOTS;

const TABLE = [
  '| Tablet | Condition | Price |',
  '| --- | --- | --- |',
  '| [Tab Active 3, Star City](https://shop.example.com/a) | Not stated; assume used | **Rs 24,499** |',
  '| [Tab Active 3, Daraz listing](https://shop.example.com/b) | Assume used | Rs 20,999 |',
  '| [price comparison notes](</home/me/project/docs/price-comparison.md:12>) | Written today | None |',
].join('\n');

const LONG = 'a long label that says what the page is about '.repeat(4).trim();
const PROSE = [
  `Read [${LONG}](https://shop.example.com/long) first.`,
  '',
  `Then [${'nested-folder/'.repeat(12)}notes.md](</home/me/project/notes.md>).`,
].join('\n');

let script = '';
let styles = '';

test.beforeAll(async () => {
  const bundle = await build({
    stdin: {
      contents: `
        import { createRoot } from 'react-dom/client';
        import { MarkdownBody } from '@/components/markdown-body';
        window.draw = (text) => createRoot(document.getElementById('message')).render(<MarkdownBody>{text}</MarkdownBody>);
      `,
      loader: 'tsx',
      resolveDir: ROOT,
    },
    bundle: true,
    write: false,
    outdir: 'unused',
    format: 'iife',
    jsx: 'automatic',
    loader: { '.css': 'empty' },
    define: { 'process.env.NODE_ENV': '"production"', 'process.env': '{}' },
    logLevel: 'error',
  });
  script = bundle.outputFiles.find((file) => file.path.endsWith('.js'))!.text;
  const from = join(ROOT, 'src/app/globals.css');
  const source = readFileSync(from, 'utf8').replace(/@import\s+['"]\.\/themes\.css['"];/, () =>
    readFileSync(join(ROOT, 'src/app/themes.css'), 'utf8'));
  styles = (await postcss([tailwindcss({ config: join(ROOT, 'tailwind.config.ts') }), autoprefixer]).process(source, { from })).css;
});

async function draw(page: Page, width: number, text: string): Promise<void> {
  await page.setViewportSize({ width, height: 700 });
  await page.route('**/*', (route) => route.abort());
  await page.setContent('<html class="dark"><body><div id="message" style="padding:16px"></div></body></html>');
  await page.addStyleTag({ content: styles });
  await page.addScriptTag({ content: script });
  await page.evaluate((words) => (window as unknown as { draw(text: string): void }).draw(words), text);
  await expect(page.locator('#message [data-slot="badge"]').first()).toBeVisible();
}

async function shoot(page: Page, name: string): Promise<void> {
  if (!SHOTS) return;
  mkdirSync(SHOTS, { recursive: true });
  await page.screenshot({ path: join(SHOTS, `${name}.png`) });
}

/** How many lines the words of each badge take. */
const linesOf = (page: Page, testId: string) =>
  page.getByTestId(testId).evaluateAll((badges) => badges.map((badge) => {
    const tops = [...badge.querySelectorAll('span')].flatMap((words) => {
      const range = document.createRange();
      range.selectNodeContents(words);
      return [...range.getClientRects()].map((rect) => Math.round(rect.top));
    });
    return new Set(tops).size;
  }));

const pageOverflow = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);

for (const [name, testId, count] of [['web link', 'markdown-web-badge', 2], ['file', 'markdown-file-link', 1]] as const) {
  test(`a ${name} badge in a table on a phone stays on one line`, async ({ page }) => {
    await draw(page, 390, TABLE);
    await shoot(page, 'table-phone');
    expect(await linesOf(page, testId)).toEqual(Array(count).fill(1));
  });
}

test('a table with badges on a phone scrolls inside itself', async ({ page }) => {
  await draw(page, 390, TABLE);
  const table = page.locator('table');
  await table.evaluate((node) => { node.scrollLeft = node.scrollWidth; });
  await expect(page.getByText('Rs 24,499')).toBeInViewport({ ratio: 0.95 });
  expect(await pageOverflow(page)).toBe(0);
});

test('a table with badges on a desktop fits without scrolling', async ({ page }) => {
  await draw(page, 1280, TABLE);
  await shoot(page, 'table-desktop');
  expect(await linesOf(page, 'markdown-web-badge')).toEqual([1, 1]);
  expect(await page.locator('table').evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);
  expect(await pageOverflow(page)).toBe(0);
});

test('a long badge outside a table still wraps inside the message', async ({ page }) => {
  await draw(page, 390, PROSE);
  await shoot(page, 'prose-phone');
  for (const testId of ['markdown-web-badge', 'markdown-file-link']) {
    expect((await linesOf(page, testId))[0]).toBeGreaterThan(1);
    const box = (await page.getByTestId(testId).boundingBox())!;
    expect(box.x + box.width).toBeLessThanOrEqual(390 - 16);
  }
  expect(await pageOverflow(page)).toBe(0);
});
