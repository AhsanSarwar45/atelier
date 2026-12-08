/**
 * A PDF attached to a message reaches the agent (task #101).
 *
 * A PDF sent from a phone went to Claude as an embedded binary resource, and
 * the Claude adapter drops those without a word. The agent then said, truly,
 * that it had no file. A PDF sent with no words beside it was worse: the empty
 * text block reached Claude as an empty user turn and came back as
 * "This model does not support assistant message prefill".
 *
 * Live, because the thing under test is what the real adapter does with the
 * file it is handed.
 *
 *   BEADS_E2E_LIVE_PROVIDERS=1 scripts/workbench-e2e.sh tests/e2e/an-attached-pdf-reaches-the-agent.spec.ts
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-attached-pdf');
const SHOTS = 'tests/results';
const TURN_MS = 600_000;
const ANSWER_MS = 240_000;
const SECRET = 'MARIGOLD-4471';

/** A one-page PDF whose only text is the secret, with a correct xref table. */
function pdf(text: string): Buffer {
  const stream = `BT /F1 24 Tf 72 700 Td (${text}) Tj ET`;
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ];
  let out = '%PDF-1.4\n';
  const offsets: number[] = [];
  objects.forEach((body, i) => {
    offsets.push(out.length);
    out += `${i + 1} 0 obj\n${body}\nendobj\n`;
  });
  const xref = out.length;
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  for (const at of offsets) out += `${String(at).padStart(10, '0')} 00000 n \n`;
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(out, 'latin1');
}

async function openChat(page: Page, request: { post: Function }, project: Project): Promise<void> {
  const started = await request.post('/api/workbench/command', {
    data: { type: 'session.start', projectId: project.id, projectPath: project.path, provider: 'claude', permissionMode: 'bypassPermissions' },
  });
  expect(started.ok(), await started.text()).toBe(true);
  const sessionId = ((await started.json()) as { id: string }).id;
  await page.goto(`/project?id=${project.id}&tab=chat&chat=${sessionId}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
}

test.describe('a PDF attached to a message', () => {
  test.describe.configure({ mode: 'serial', timeout: TURN_MS });
  test.skip(process.env.BEADS_E2E_LIVE_PROVIDERS !== '1', 'needs the real Claude adapter');

  let project: Project | undefined;
  let file = '';

  test.beforeAll(async ({ request }) => {
    rmSync(ROOT, { recursive: true, force: true });
    const path = join(ROOT, 'project');
    mkdirSync(path, { recursive: true });
    // Outside the project and its parents, so an agent that was not given the
    // file cannot find it by searching nearby folders and answer anyway.
    file = join(mkdtempSync(join(tmpdir(), 'atelier-pdf-')), 'brief.pdf');
    writeFileSync(file, pdf(`The code word is ${SECRET}`));
    const made = await request.post('/api/projects', { data: { name: 'attached-pdf', path, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    project = (await made.json()) as Project;
  });

  test.afterAll(async ({ request }) => {
    if (project) await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
    if (file) rmSync(join(file, '..'), { recursive: true, force: true });
  });

  test.beforeEach(async ({ page }) => {
    mkdirSync(SHOTS, { recursive: true });
    await page.setViewportSize({ width: 1100, height: 800 });
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
  });

  test('the agent reads the PDF it was sent', async ({ page, request }) => {
    await openChat(page, request, project!);
    await page.getByTestId('image-input').setInputFiles(file);
    const composer = page.getByTestId('composer');
    await composer.fill('What is the code word in the attached PDF? Reply with the code word only.');
    await composer.press('ControlOrMeta+Enter');
    await expect(page.getByTestId('assistant-message').last()).toContainText(SECRET, { timeout: ANSWER_MS });
    await page.screenshot({ path: `${SHOTS}/task-101-pdf-read.png` });
  });

  test('a PDF sent with no words is answered, not refused', async ({ page, request }) => {
    await openChat(page, request, project!);
    await page.getByTestId('image-input').setInputFiles(file);
    await page.getByTestId('composer').press('ControlOrMeta+Enter');
    // Given only the file, the agent reads it, so its answer names the code word.
    await expect(page.getByTestId('assistant-message').last()).toContainText(SECRET, { timeout: ANSWER_MS });
    await expect(page.getByText('prefill')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/task-101-pdf-alone.png` });
  });
});
