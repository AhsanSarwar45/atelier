import { rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * The chat draws everything the agent does.
 *
 * The manager's fault, 2026-08-17: `/compact` answered and they saw nothing, the
 * commands the agent ran had no output on them, and picking bypass in the mode
 * menu came back as a 500. What must hold now is that nothing the SDK sends is
 * dropped, that a command opens onto what it ran and printed, and that one
 * control opens the lot (docs/agent-workbench.md §8.2.4).
 *
 * Run: BEADS_E2E_URL=http://127.0.0.1:3017 BEADS_E2E_BACKEND=http://127.0.0.1:3018 \
 *      npx playwright test tests/e2e/chat-everything.spec.ts
 */

/** Starting an agent and hearing back what it can do is a process launch. */
const HELLO_MS = 120_000;
/** A turn that runs a command and comes back. */
const TURN_MS = 180_000;

function backend(): string {
  return process.env.BEADS_E2E_BACKEND ?? '';
}

interface Project {
  id: string;
  path: string;
}

function pickProject(projects: Project[]): Project {
  expect(projects.length, 'the instance lists no projects').toBeGreaterThan(0);
  return process.env.BEADS_E2E_PROJECT
    ? projects.find((p) => p.id === process.env.BEADS_E2E_PROJECT)!
    : projects[0]!;
}

interface PastChat {
  sessionId: string | null;
  externalId: string | null;
  origin: string;
  title: string | null;
}

/**
 * Which of these past chats ran something, by the SDK's own record.
 *
 * Asked of the agent SDK rather than guessed from the fact that a chat has
 * words in it: a conversation that only ever talked owes the screen no command
 * rows, and demanding some of it failed a build that was behaving perfectly
 * (bw-1u1.25). The SDK is the sidecar's dependency, not the app's, so it is
 * resolved from where it actually lives.
 */
async function thoseThatRanSomething(chats: PastChat[], dir: string): Promise<PastChat[]> {
  // `__dirname`, not `import.meta.url`: this file is loaded as CommonJS, and
  // reaching for the other one stopped the whole spec file loading at all.
  const fromSidecar = createRequire(resolve(__dirname, '../../workbench/package.json'));
  const { getSessionMessages } = await import(
    pathToFileURL(fromSidecar.resolve('@anthropic-ai/claude-agent-sdk')).href
  );

  const ran: PastChat[] = [];
  for (const chat of chats) {
    let messages: { message?: { content?: unknown } }[];
    try {
      messages = await getSessionMessages(chat.externalId, { dir });
    } catch {
      continue; // Its record has moved or gone; the next candidate will do.
    }
    const usedATool = messages.some((m) => {
      const content = m.message?.content;
      return Array.isArray(content) && content.some((b) => (b as { type?: string })?.type === 'tool_use');
    });
    if (usedATool) ran.push(chat);
  }
  return ran;
}

/**
 * A project for this run to open a chat in, made once however many cases ask.
 *
 * Cases that need one ask for one, and several of them run at the same time.
 * A `POST /api/projects` that loses that race is not a failure of the case
 * making it — the project it wanted now exists — so the list is read again
 * before anything is called wrong.
 */
async function ensureProject(request: APIRequestContext, name: string): Promise<void> {
  const api = backend();
  const listed = (await (await request.get(`${api}/api/projects`)).json()) as Project[];
  if (listed.length > 0) return;
  const made = await request.post(`${api}/api/projects`, { data: { name, path: process.cwd() } });
  if (made.ok()) return;
  const now = (await (await request.get(`${api}/api/projects`)).json()) as Project[];
  expect(now.length, 'the isolated run could not add its worktree').toBeGreaterThan(0);
}

/** A chat of its own for this case, with nothing said in it. */
async function freshChat(request: APIRequestContext, page: Page): Promise<{ project: Project; id: string }> {
  const api = backend();
  const projects = (await (await request.get(`${api}/api/projects`)).json()) as Project[];
  const project = pickProject(projects);

  const started = (await (
    await request.post(`${api}/api/workbench/command`, {
      data: { type: 'session.start', projectId: project.id, projectPath: project.path, provider: 'claude' },
    })
  ).json()) as { id: string };

  await page.goto(`/project?id=${project.id}&tab=chat&chat=${started.id}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });
  // The menus arrive when the session announces itself; nothing is steerable
  // before that, and a case that clicks too early is testing the clock.
  await page.getByTestId('mode-picker').waitFor({ timeout: HELLO_MS });
  return { project, id: started.id };
}

/**
 * Sends one turn and waits for it to be on the page.
 *
 * Escape first, because a line starting with `/` opens the command menu and
 * Enter would pick an entry out of it rather than send anything (§7). What each
 * case then waits for is its OWN evidence: waiting to SEE the chat busy races a
 * local command, which answers before a screen can be sampled.
 */
/**
 * Lets this chat run a command without stopping to ask.
 *
 * Through the picker, because that is the path the manager uses and the mode
 * the SDK refused outright before this job (§3.1) — a case that needs a command
 * to have run is also the case that proves the switch took.
 */
async function letItRun(page: Page): Promise<void> {
  const picker = page.getByTestId('mode-picker');
  await picker.click();
  await page.locator('[data-testid="mode-picker-option"][data-value="bypassPermissions"]').click();
  await expect.poll(async () => picker.getAttribute('data-current'), { timeout: 60_000 }).toBe('bypassPermissions');
}

async function say(page: Page, text: string): Promise<void> {
  await page.getByTestId('composer').fill(text);
  await page.getByTestId('composer').press('Escape');
  await page.getByTestId('composer').press('Enter');
  await expect(page.getByTestId('user-message').filter({ hasText: text })).toBeVisible({ timeout: 60_000 });
}

test.describe('the chat draws everything the agent does', () => {
  test.describe.configure({ timeout: 420_000 });

  test('Escape pulls an unprocessed prompt out of the transcript and back into the composer', async ({ page, request }) => {
    await ensureProject(request, 'escape-recall');
    await freshChat(request, page);

    let releaseResponse = () => {};
    const released = new Promise<void>((resolve) => { releaseResponse = resolve; });
    await page.route('**/api/workbench/command', async (route) => {
      const command = route.request().postDataJSON() as { type?: string } | null;
      if (command?.type !== 'prompt.send') return route.continue();
      const response = await route.fetch();
      await released;
      await route.fulfill({ response });
    });

    const text = 'testing';
    const composer = page.getByTestId('composer');
    const echo = page.getByTestId('user-message').filter({ hasText: text });
    await composer.fill(text);
    await composer.press('Enter');
    // Waited for rather than assumed. Escaping before the line is on the page
    // asks nothing of the retraction: `toHaveCount(0)` would then hold because
    // the line never arrived, and the case would pass with the server telling
    // the screen nothing about what it had just recorded (bw-2c0x).
    await expect(echo).toHaveCount(1, { timeout: 60_000 });
    await page.screenshot({ path: 'tests/results/escape-recall-before.png', fullPage: false });

    await composer.press('Escape');
    await expect(composer).toHaveValue(text);
    releaseResponse();
    await expect(echo).toHaveCount(0, { timeout: 60_000 });
    await page.screenshot({ path: 'tests/results/escape-recall-after.png', fullPage: false });
  });

  /**
   * The line is on the page before the server has heard of it.
   *
   * The send request is blocked in the browser and never reaches the sidecar,
   * so nothing can have been recorded and no echo can be on its way. Anything
   * rendered while it is blocked was rendered by this page. Before bw-2c0x nothing was:
   * the composer emptied and the transcript stayed as it was for a whole round
   * trip, which is what made sending feel like it had not happened.
   */
  test('a sent line is on the page before the server has it, and only once after', async ({ page, request }) => {
    await ensureProject(request, 'optimistic-echo');
    await freshChat(request, page);

    let releaseRequest = () => {};
    const released = new Promise<void>((resolve) => { releaseRequest = resolve; });
    await page.route('**/api/workbench/command', async (route) => {
      const command = route.request().postDataJSON() as { type?: string } | null;
      if (command?.type !== 'prompt.send') return route.continue();
      await released;
      await route.continue();
    });

    const text = 'drawn before it is sent';
    const composer = page.getByTestId('composer');
    const echo = page.getByTestId('user-message').filter({ hasText: text });
    await composer.fill(text);
    await composer.press('Enter');

    // Drawn, with the send still stopped at the door.
    await expect(echo).toHaveCount(1, { timeout: 10_000 });
    await expect(composer).toHaveValue('');
    await page.screenshot({ path: 'tests/results/sent-line-drawn-at-once.png', fullPage: false });

    // And when the server's own copy arrives it takes the place of the drawn
    // one rather than joining it.
    releaseRequest();
    await expect(page.getByTestId('user-message').filter({ hasText: text }))
      .toHaveCount(1, { timeout: 60_000 });
    // Wait a moment in case a late echo duplicates the line.
    await page.waitForTimeout(3_000);
    await expect(echo).toHaveCount(1);
    await page.screenshot({ path: 'tests/results/sent-line-once-after-echo.png', fullPage: false });
  });

  /**
   * The line does not blink as the server's copy takes over.
   *
   * Every change to the transcript is recorded while one turn is sent, and the
   * whole record is read afterwards: an empty user bubble on any single frame
   * is the failure, and a frame is far too short to catch by sampling. The
   * sidecar writes a line as `message.started` and its words two rows later, so
   * before bw-w29l there was always at least one frame with the row present and
   * empty — read on the running app as the words vanishing and coming back.
   */
  test('a sent line never blinks empty while the server takes it over', async ({ page, request }) => {
    await ensureProject(request, 'no-blink');
    await freshChat(request, page);

    // Every mutation anywhere in the chat, as the list of what the user's own
    // rows said at that moment.
    await page.evaluate(() => {
      const seen: string[][] = [];
      (window as unknown as { seen: string[][] }).seen = seen;
      const read = () => seen.push(
        Array.from(document.querySelectorAll('[data-testid="user-message"]'))
          .map((row) => (row.textContent ?? '').trim()),
      );
      read();
      new MutationObserver(read).observe(document.body, {
        subtree: true, childList: true, characterData: true,
      });
    });

    const text = 'this line must not blink';
    await page.getByTestId('composer').fill(text);
    await page.getByTestId('composer').press('Enter');
    await expect(page.getByTestId('user-message').filter({ hasText: text })).toHaveCount(1, { timeout: 60_000 });
    // Long enough for every frame of the server's own four rows to have landed.
    await page.waitForTimeout(5_000);

    const seen = await page.evaluate(() => (window as unknown as { seen: string[][] }).seen);
    // Once the line is up it is never empty and never doubled, on any frame.
    const first = seen.findIndex((frame) => frame.some((said) => said.includes(text)));
    expect(first, 'the line never appeared at all').toBeGreaterThanOrEqual(0);
    const after = seen.slice(first);
    const blinks = after.filter((frame) => !frame.some((said) => said.includes(text)));
    expect(blinks, `the line left the screen on ${blinks.length} frame(s)`).toEqual([]);
    const empties = after.filter((frame) => frame.some((said) => said === ''));
    expect(empties, `an empty bubble was drawn on ${empties.length} frame(s)`).toEqual([]);
    const doubled = after.filter((frame) => frame.filter((said) => said.includes(text)).length > 1);
    expect(doubled, `the line was drawn twice on ${doubled.length} frame(s)`).toEqual([]);
  });

  test('the mode picker takes bypass, and says so in the chat', async ({ page, request }) => {
    await freshChat(request, page);

    const picker = page.getByTestId('mode-picker');
    await picker.click();
    const bypass = page.locator('[data-testid="mode-picker-option"][data-value="bypassPermissions"]');
    await bypass.waitFor({ timeout: 30_000 });
    await bypass.click();

    // The mode the SDK refused outright until the session was launched with
    // permission to switch (bw-1u1, §3.1).
    await expect.poll(async () => picker.getAttribute('data-current'), { timeout: 60_000 }).toBe('bypassPermissions');
    await expect(page.getByTestId('steer-error')).toBeHidden();
    // A chat that quietly stopped asking about tools is a trap, so it is said.
    await expect(page.getByTestId('note-row').filter({ hasText: 'bypassPermissions' })).toBeVisible({
      timeout: 30_000,
    });
  });

  test('a chat in the safe mode still asks before it runs anything', async ({ page, request }) => {
    await freshChat(request, page);

    // Every chat is now launched with PERMISSION to switch to bypass, which is
    // a different thing from being in it (§3.1). What must still be true is
    // that a chat nobody switched stops and asks — the whole permission story
    // rests on it, and a flag with "dangerously" in its name is worth proving
    // rather than reasoning about (bw-1u1.17).
    await expect(page.getByTestId('mode-picker')).toHaveAttribute('data-current', 'default');
    // Something the safe mode really does stop for. Its own definition is
    // "prompts for dangerous operations", and measured 2026-08-17 an `echo` is
    // waved straight through — so a case built on one would pass whether the
    // cards worked or not.
    await say(page, 'Create a file called ask-me-first.txt here containing the word hello. Say nothing else.');

    const card = page.locator('[data-testid="permission-card"][data-ask-state="open"]').first();
    await card.waitFor({ timeout: TURN_MS });
    await expect(card).toContainText('Allow');

    // Denied, so the case leaves nothing running behind it.
    await card.getByTestId('permission-deny').click();
    await expect(page.locator('[data-testid="permission-card"][data-ask-state="resolved"]').first()).toBeVisible({
      timeout: 60_000,
    });
  });

  /**
   * Auto-approve, which this app carries out itself, for an account that
   * cannot use the provider's own automatic modes.
   *
   * Built on the same prompt as the safe-mode case above, and for the same
   * reason: `echo` is waved through by the asking mode, so a case built on one
   * would pass whether the mode worked or not. Writing a file is something the
   * asking mode really does stop for — which is exactly what makes it proof
   * that nothing stopped here (bw-0z25.1).
   */
  test('the app answers the permission question itself, and says that it did', async ({ page, request }) => {
    await ensureProject(request, 'nobody-asked-me');
    const { project } = await freshChat(request, page);
    // A name of this run's own. The file is really written — that is the
    // point — and a fixed name left behind by an earlier run is one the agent
    // reads, finds already correct, and returns from without ever asking
    // (measured 2026-09-21: the case then proves nothing at all).
    const written = `nobody-asked-me-${Date.now()}.txt`;

    // First the same question in the provider's own asking mode, so that what
    // follows is measured against this chat rather than against a description
    // of one. Writing a file is something that mode really does stop for; an
    // `echo` is waved straight through, so a case built on one would pass
    // whether any of this worked or not (bw-1u1.17).
    await expect(page.getByTestId('mode-picker')).toHaveAttribute('data-current', 'default');
    await say(page, 'Create a file called ask-me-first.txt here containing the word hello. Say nothing else.');
    const waiting = page.locator('[data-testid="permission-card"][data-ask-state="open"]').first();
    await waiting.waitFor({ timeout: TURN_MS });
    await waiting.screenshot({ path: 'tests/results/permission-card-waiting.png' });
    // Refused, so the turn ends here and leaves nothing running behind it.
    // By the protocol's word for the button, never by the agent's own id for
    // it: the ids are Claude's vocabulary and nothing else's (bw-t26l.20).
    await waiting.locator('[data-ask-kind="reject_once"]').first().click();
    await expect(page.locator('[data-testid="permission-card"][data-ask-state="open"]')).toHaveCount(0, {
      timeout: 60_000,
    });

    // Auto-approve is its own setting, beside the mode. Turned on while the
    // chat is in plan mode, it leaves the chat in plan mode — the reason it
    // stopped being a mode of its own (bw-q8ehk.1).
    const modes = page.getByTestId('mode-picker');
    await modes.click();
    await page.locator('[data-testid="mode-picker-option"][data-value="plan"]').click();
    await expect.poll(async () => modes.getAttribute('data-current'), { timeout: 60_000 }).toBe('plan');
    await modes.click();
    await expect(page.locator('[data-testid="mode-picker-option"][data-value="atelierAuto"]')).toHaveCount(0);
    await page.keyboard.press('Escape');

    const picker = page.getByTestId('auto-approve-picker');
    await expect(picker).toHaveAttribute('data-current', 'off');
    await picker.click();
    await page.locator('[data-testid="auto-approve-picker-option"][data-value="on"]').click();
    await expect.poll(async () => picker.getAttribute('data-current'), { timeout: 60_000 }).toBe('on');
    await expect(modes).toHaveAttribute('data-current', 'plan');
    await expect(page.getByTestId('steer-error')).toBeHidden();
    await picker.click();
    await page.locator('[data-testid="auto-approve-picker-option"]').first().waitFor({ timeout: 30_000 });
    await page.screenshot({ path: 'tests/results/auto-approve-in-plan-mode.png' });
    await page.keyboard.press('Escape');

    // Back to the asking mode for the write, which plan mode would not make.
    // Auto-approve stays on across the change.
    await modes.click();
    await page.locator('[data-testid="mode-picker-option"][data-value="default"]').click();
    await expect.poll(async () => modes.getAttribute('data-current'), { timeout: 60_000 }).toBe('default');
    await expect(picker).toHaveAttribute('data-current', 'on');

    await say(page, `Create a file called ${written} here containing the word hello. Say nothing else.`);

    // The card is answered, and marked as answered by the app rather than by
    // them. Waiting on the resolved card first: an open card that is answered a
    // moment later would still satisfy an assertion made the other way round.
    const answered = page.locator('[data-testid="permission-card"][data-answered-by="atelier"]').first();
    await answered.waitFor({ timeout: TURN_MS });
    await expect(answered).toContainText('Approved automatically');
    await answered.screenshot({ path: 'tests/results/auto-approve-card-answered.png' });
    // And nothing was ever put to them.
    await expect(page.locator('[data-testid="permission-card"][data-ask-state="open"]')).toHaveCount(0);

    // The tool actually ran. A card that says "Approved automatically" over a
    // request the agent never got to carry out proves only the drawing.
    await expect(page.getByTestId('tool-toggle').filter({ hasText: written }).first()).toBeVisible({
      timeout: TURN_MS,
    });
    // And it still says the app answered it after the chat is closed and
    // opened again. A reopened chat is not replayed in the browser: the server
    // folds the record and sends the finished transcript, and that fold was
    // dropping the mark — the same card came back reading "Allowed", which is
    // what it says when they pressed it themselves (bw-0z25.1).
    await page.reload();
    const reopened = page.locator('[data-testid="permission-card"][data-answered-by="atelier"]').first();
    await reopened.waitFor({ timeout: 60_000 });
    await expect(reopened).toContainText('Approved automatically');
    await expect(page.getByTestId('auto-approve-picker')).toHaveAttribute('data-current', 'on');

    // It was written into the project the chat is working in, so it is taken
    // away again. A case that leaves files in the tree it ran against is a
    // case the next run of it fails on.
    await rm(join(project.path, written), { force: true });
  });

  test('compact says why it could not, instead of saying nothing', async ({ page, request }) => {
    await freshChat(request, page);
    await say(page, '/compact');

    // The answer the SDK sent twice and the chat drew neither time. A chat this
    // short cannot be compacted, so what must appear is the reason.
    await expect(page.getByTestId('note-row').filter({ hasText: /compact/i }).first()).toBeVisible({
      timeout: TURN_MS,
    });
  });

  test('the compact answer is drawn, and drawn exactly once', async ({ page, request }) => {
    await freshChat(request, page);
    await say(page, '/compact');
    const answer = page.getByTestId('note-row').filter({ hasText: /not enough messages to compact/i });
    await answer.first().waitFor({ timeout: TURN_MS });

    // The SDK reports this in two shapes — a status carrying the reason, and a
    // message it wrote itself with the same sentence in it. Both are kept in
    // the log; exactly one is drawn (§8.2.4). It used to assert "at most one",
    // which zero satisfies, on a machine where the answer may never come at all
    // (bw-1u1.35).
    const drawn = await page
      .getByTestId('transcript')
      .evaluate((el) => (el.textContent ?? '').match(/not enough messages to compact/gi)?.length ?? 0);
    expect(drawn, 'the compact answer was not drawn exactly once').toBe(1);

    // And it is the machine speaking, not an echo of what they typed.
    await expect(answer).toHaveCount(1);
    await expect(page.getByTestId('user-message').filter({ hasText: '/compact' })).toHaveCount(1);
  });

  test('a command row opens onto what it ran and what it printed', async ({ page, request }) => {
    await freshChat(request, page);
    await letItRun(page);
    await say(page, 'Run exactly this in the shell and say nothing else: echo atelier-was-here');

    const row = page.getByTestId('tool-row').filter({ hasText: 'Bash' }).first();
    await row.waitFor({ timeout: TURN_MS });
    // Shut to begin with: a transcript of open command bodies is unreadable.
    await expect(row).toHaveAttribute('data-open', 'false');

    await row.getByTestId('tool-toggle').click();
    await expect(row).toHaveAttribute('data-open', 'true');
    // What it was asked to do, and what came back — the half the browser used
    // to throw away (bw-1u1).
    await expect(row.getByTestId('tool-input')).toContainText('echo atelier-was-here');
    await expect(row.getByTestId('tool-output')).toContainText('atelier-was-here');
  });

  test('one control opens everything, and it is remembered', async ({ page, request }) => {
    const { project, id } = await freshChat(request, page);
    await letItRun(page);
    await say(page, 'Run exactly this in the shell and say nothing else: echo opened-by-one-key');

    const row = page.getByTestId('tool-row').first();
    await row.waitFor({ timeout: TURN_MS });
    await expect(row).toHaveAttribute('data-open', 'false');

    // Ctrl+O, because that is the key that does it in their terminal.
    await page.keyboard.press('Control+o');
    await expect(row).toHaveAttribute('data-open', 'true');
    await expect(page.getByTestId('toggle-open-all')).toHaveAttribute('data-open-all', 'true');

    // A way of reading, not a property of one chat: it survives a reload.
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${id}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });
    await expect(page.getByTestId('toggle-open-all')).toHaveAttribute('data-open-all', 'true', { timeout: 30_000 });
    await expect(page.getByTestId('tool-row').first()).toHaveAttribute('data-open', 'true', { timeout: 60_000 });

    // Put back, so a later case does not inherit a transcript with everything open.
    await page.keyboard.press('Control+o');
    await expect(page.getByTestId('toggle-open-all')).toHaveAttribute('data-open-all', 'false');
  });

  test('the one control shuts a command the user opened by hand', async ({ page, request }) => {
    await freshChat(request, page);
    await letItRun(page);
    await say(page, 'Run exactly this in the shell and say nothing else: echo shut-by-one-key');

    const row = page.getByTestId('tool-row').first();
    await row.waitFor({ timeout: TURN_MS });
    const control = page.getByTestId('toggle-open-all');
    if ((await control.getAttribute('data-open-all')) === 'true') {
      await page.keyboard.press('Control+o');
      await expect(control).toHaveAttribute('data-open-all', 'false');
    }

    await row.getByTestId('tool-toggle').click();
    await expect(row).toHaveAttribute('data-open', 'true');

    // A row touched by hand used to pin itself for good, so the control that
    // opens and shuts every row at once stopped reaching it — and the button
    // reading "show less" did not show less (bw-1u1.24).
    await page.keyboard.press('Control+o');
    await expect(control).toHaveAttribute('data-open-all', 'true');
    await page.keyboard.press('Control+o');
    await expect(control).toHaveAttribute('data-open-all', 'false');
    await expect(row).toHaveAttribute('data-open', 'false');
  });

  test('putting the command list away keeps what they typed', async ({ page, request }) => {
    await freshChat(request, page);

    await page.getByTestId('composer').fill('/compact');
    await page.getByTestId('command-menu').waitFor({ timeout: 60_000 });
    await page.getByTestId('composer').press('Escape');

    // The list goes; the line stays. Escape used to empty the box, so a command
    // they meant to send exactly as typed could not be sent at all (bw-1u1.14).
    await expect(page.getByTestId('command-menu')).toBeHidden();
    await expect(page.getByTestId('composer')).toHaveValue('/compact');
  });

  test('a remembered way of reading survives a reload', async ({ page, request }) => {
    const { project, id } = await freshChat(request, page);

    // The sibling of the control above, and it had the same fault: a way of
    // reading written back from an effect is overwritten by the value the
    // screen started at, so it never survived a reload (bw-1u1.13).
    const button = page.getByTestId('toggle-everything');
    const before = await button.getAttribute('data-showing-everything');
    await button.click();
    const after = before === 'true' ? 'false' : 'true';
    await expect(button).toHaveAttribute('data-showing-everything', after);

    await page.goto(`/project?id=${project.id}&tab=chat&chat=${id}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });
    await expect(button).toHaveAttribute('data-showing-everything', after, { timeout: 30_000 });

    // Put back, so a later case starts where a chat normally starts.
    await button.click();
    await expect(button).toHaveAttribute('data-showing-everything', before ?? 'false');
  });

  test('an imported chat draws its commands, not only its sentences', async ({ page, request }) => {
    const api = backend();
    const projects = (await (await request.get(`${api}/api/projects`)).json()) as Project[];
    const project = pickProject(projects);
    const q = new URLSearchParams({ project: project.id, path: project.path });
    const rows = (await (await request.get(`${api}/api/workbench/restore?${q}`)).json()) as PastChat[];
    // Every past chat whose SDK record shows a tool call, rather
    // than whichever came first: a conversation that only ever talked owes the
    // screen no command rows (bw-1u1.25).
    const candidates = rows.filter((r) => r.origin === 'terminal' && r.externalId).slice(0, 8);
    const ran = await thoseThatRanSomething(candidates, project.path);
    test.skip(ran.length === 0, 'no past terminal chat on this instance whose record holds a command');

    // Tried in turn, because one already continued INSIDE the app keeps its
    // words-only copy on purpose — its live turns are the only copy of those —
    // and there is no way to tell which from out here. The rule still bites: if
    // the import lost commands, none of them draws any and this goes red.
    const drew: string[] = [];
    for (const past of ran) {
      // Opened, which reads it and starts nothing (docs/designs/app-shell.md §1.9).
      const opened = (await (
        await request.post(`${api}/api/workbench/command`, {
          data: {
            type: 'session.open',
            sessionId: past.sessionId ?? undefined,
            externalId: past.externalId,
            provider: 'claude',
            projectId: project.id,
            projectPath: project.path,
          },
        })
      ).json()) as { id: string };

      await page.goto(`/project?id=${project.id}&tab=chat&chat=${opened.id}`);
      await page.getByTestId('chat-tab').waitFor({ timeout: HELLO_MS });

      // The manager's screenshot: the same chat drawn in their terminal showed
      // every command and its output, and drawn here showed sentences alone
      // (§6.3.2).
      const found = await page
        .getByTestId('tool-row')
        .first()
        .waitFor({ timeout: 45_000 })
        .then(() => true)
        .catch(() => false);
      drew.push(`${past.externalId}: ${found ? 'drew its commands' : 'drew none'}`);
      if (found) break;
    }
    expect(drew.join('; '), 'no past chat whose record holds a command drew one').toContain('drew its commands');

    const commands = page.getByTestId('tool-row');
    const first = commands.first();
    await first.getByTestId('tool-toggle').click();
    await expect(first).toHaveAttribute('data-open', 'true');
    // Its result came out of the record with it, so an old command opens the
    // same way a live one does.
    await expect(first.getByTestId('tool-input').or(first.getByTestId('tool-output')).first()).toBeVisible();
  });
});
