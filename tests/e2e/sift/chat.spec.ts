/** The chat beside a video: scripts/sift-e2e.sh chat */
import { asked, at, button, expect, hold, player, playing, sift, SHOT, test, time, watch } from './helpers';

import type { Page } from '@playwright/test';


const panel = (page: Page) => page.getByRole('complementary', { name: 'Chat' });
const input = (page: Page) => panel(page).getByRole('textbox', { name: /message/i });

/// given: a playing video with its panel closed
/// when: Chat is opened, a message is sent, and the panel is closed
/// then: opening starts no agent, the reply appears beside the video, and the video plays all the time in the same element
test('the video continues while the user chats', async ({ page, request }) => {
  test.setTimeout(90_000);
  await sift(request, { chatting01: { level: 70, duration: 120 } });
  await watch(page, 'chatting01');
  await page.evaluate(() => {
    const video = document.querySelector('video')!;
    const stops: string[] = [];
    for (const name of ['pause', 'emptied', 'waiting']) video.addEventListener(name, () => stops.push(name));
    Object.assign(window, { stops, theVideo: video });
  });
  await expect(panel(page)).toHaveCount(0);
  await button(page, 'Chat').click();
  await expect(input(page)).toBeVisible();
  await page.waitForTimeout(1000);
  expect(await asked({ kind: 'agent' }), 'opening the panel started an agent').toEqual([]);
  await input(page).fill('What does he mean?');
  await input(page).press('Enter');
  await expect(panel(page).getByText(/He explains this at/)).toBeVisible({ timeout: 30_000 });
  const [video, side] = [await player(page).boundingBox(), await panel(page).boundingBox()];
  expect(side!.x, 'the chat is beside the video').toBeGreaterThanOrEqual(video!.x + video!.width - 1);
  await page.screenshot({ path: SHOT('video-chat') });
  await button(page, 'Chat').click();
  await expect(panel(page)).toHaveCount(0);
  await playing(page);
  expect(await page.evaluate(() => { const own = window as unknown as { stops: string[]; theVideo: HTMLVideoElement }; return [own.stops, own.theVideo === document.querySelector('video')]; })).toEqual([[], true]);
});

/// given: a held video and the open chat
/// when: the user types text with every shortcut of the player in the message input
/// then: the text is in the input, and the position, speed, sound and size of the player are unchanged
test('typing in the chat never controls the player', async ({ page, request }) => {
  await sift(request, { typing0001: { level: 70 } });
  await watch(page, 'typing0001');
  await hold(page);
  await button(page, 'Chat').click();
  const state = () => page.evaluate(() => { const one = document.querySelector('video')!; return [one.currentTime, one.playbackRate, one.muted, one.volume, one.paused, document.fullscreenElement === null]; });
  const before = await state();
  await input(page).click();
  const text = 'k jlm cvqtfi 0123456789 ,. <> sN?';
  await page.keyboard.type(text);
  for (const key of ['ArrowLeft', 'ArrowUp', 'Home', 'End', 'Backspace']) await page.keyboard.press(key);
  expect(await state()).toEqual(before);
  await expect(input(page)).toHaveText(text.slice(0, -1));
});

/// given: a reply that names 0:20
/// when: the user selects that time
/// then: the video moves to 20 seconds
test('a time in a reply moves the video', async ({ page, request }) => {
  await sift(request, { timelink01: { level: 70 } });
  await watch(page, 'timelink01');
  await hold(page);
  await button(page, 'Chat').click();
  await input(page).fill('Where?');
  await input(page).press('Enter');
  await panel(page).getByRole('button', { name: '0:20' }).click({ timeout: 30_000 });
  await at(page, 20);
  expect(await time(page)).toBeGreaterThan(18);
});

/// given: a video with one chat
/// when: New chat is used, and the page is opened again
/// then: both chats are listed, each with its own messages, and a chat opened from the Sift project links back to its video
test('a video has several chats', async ({ page, request }) => {
  test.setTimeout(120_000);
  const api = await sift(request, { several001: { level: 70 } });
  await watch(page, 'several001', '&panel=chat');
  for (const text of ['The first question', 'The second question']) {
    await input(page).fill(text);
    await input(page).press('Enter');
    await expect(panel(page).getByText(/He explains this at/)).toBeVisible({ timeout: 30_000 });
    await button(panel(page), 'New chat').click();
    await expect(panel(page).getByText(text)).toHaveCount(0);
  }
  await watch(page, 'several001', '&panel=chat');
  await panel(page).getByRole('combobox', { name: 'Chat' }).click();
  await expect(page.getByRole('option')).toHaveCount(2);
  await page.getByRole('option').last().click();
  await expect(panel(page).getByText(/The (first|second) question/).first()).toBeVisible();
  const [chat] = await api.get('videos/yt:several001/chats');
  await page.goto(`/project?id=${chat.projectId}&tab=chat&chat=${chat.id}`);
  await page.getByRole('link', { name: /Video several001/ }).click();
  await expect(page).toHaveURL(/\/sift\/video\?id=yt(:|%3A)several001/);
});

const settings = (page: Page) => page.getByRole('dialog', { name: 'Chat settings' });
const setting = (page: Page, name: string) => settings(page).getByTestId(`mobile-${name}-picker`);
async function choose(page: Page, name: string, value: string): Promise<void> {
  await setting(page, name).click();
  await page.locator(`[data-testid="mobile-${name}-picker-option"][data-value="${value}"]`).click();
  await expect(setting(page, name)).toHaveAttribute('data-current', value);
}

for (const [where, viewport] of [['desktop', { width: 1440, height: 900 }], ['phone', { width: 390, height: 844 }]] as const) {
  /// given: a second account, and a video without a chat
  /// when: account, model, effort and permission mode are chosen in Chat settings, the panel is closed and opened again, and the first message is sent
  /// then: choosing sends no message and creates no chat, the choices are kept, and the chat starts with them and still shows them
  test(`a new chat's account and model are chosen before its first message: ${where}`, async ({ page, request }) => {
    test.setTimeout(120_000);
    await page.setViewportSize(viewport);
    const api = await sift(request, { settings01: { level: 70 } });
    const { profile } = await api.post('/api/workbench/command', { type: 'profile.create', provider: 'claude', name: `Work ${where}` });
    await watch(page, 'settings01');
    await hold(page);
    await button(page, 'Chat').click();
    await expect(input(page)).toBeVisible();
    expect(await asked({ kind: 'agent' }), 'opening the panel started an agent').toEqual([]);

    await button(panel(page), 'Chat settings').click();
    await choose(page, 'account', profile.id);
    await choose(page, 'model', 'haiku');
    await choose(page, 'effort', 'high');
    await choose(page, 'mode', 'acceptEdits');
    await page.screenshot({ path: SHOT(`chat-settings-${where}`) });
    await page.keyboard.press('Escape');
    await expect(settings(page)).toHaveCount(0);
    await button(panel(page), 'Close').click();
    await expect(panel(page)).toHaveCount(0);
    await button(page, 'Chat').click();
    await button(panel(page), 'Chat settings').click();
    await expect(setting(page, 'account')).toHaveText(`Work ${where}`);
    await expect(setting(page, 'model')).toHaveAttribute('data-current', 'haiku');
    await page.keyboard.press('Escape');
    expect(await asked({ kind: 'agent', what: 'session/prompt' })).toEqual([]);
    expect(await api.get('videos/yt:settings01/chats')).toEqual([]);

    await input(page).fill('What does he mean?');
    await panel(page).getByTestId('send-button').click();
    await expect(panel(page).getByText(/He explains this at/)).toBeVisible({ timeout: 30_000 });
    const [prompt] = await asked({ kind: 'agent', what: 'session/prompt' });
    const chosen = (await asked({ kind: 'agent', what: 'session/set_config_option' })).filter((one) => one.given.sessionId === prompt.given.sessionId);
    expect(chosen.map((one) => [one.given.configId, one.given.value])).toEqual(expect.arrayContaining([['model', 'haiku'], ['effort', 'high']]));
    await button(panel(page), 'Chat settings').click();
    await expect(setting(page, 'account')).toHaveText(`Work ${where}`);
    await expect(setting(page, 'model')).toHaveAttribute('data-current', 'haiku');
    await expect(setting(page, 'effort')).toHaveAttribute('data-current', 'high');
    await expect(setting(page, 'mode')).toHaveAttribute('data-current', 'acceptEdits');
  });
}

/// given: a chat that has answered
/// when: its model and then its agent are changed in Chat settings
/// then: its next message is answered by them, as in a chat on a project's page
test('the model and the agent of a chat can be changed', async ({ page, request }) => {
  test.setTimeout(90_000);
  await sift(request, { changing01: { level: 70 } });
  await watch(page, 'changing01');
  await hold(page);
  await button(page, 'Chat').click();
  await input(page).fill('What does he mean?');
  await input(page).press('Enter');
  await expect(panel(page).getByText(/He explains this at/)).toBeVisible({ timeout: 30_000 });
  await button(panel(page), 'Chat settings').click();
  await choose(page, 'model', 'haiku');
  await expect.poll(async () => (await asked({ kind: 'agent', what: 'session/set_config_option' })).at(-1)?.given.value).toBe('haiku');
  await choose(page, 'agent', 'codex');
  await page.keyboard.press('Escape');
  const [first] = await asked({ kind: 'agent', what: 'session/prompt' });
  await input(page).fill('And then?');
  await input(page).press('Enter');
  await expect(panel(page).getByText(/He explains this at/)).toHaveCount(2, { timeout: 30_000 });
  const next = (await asked({ kind: 'agent', what: 'session/prompt' })).at(-1)!;
  expect(next.pid, 'the same agent answered').not.toBe(first.pid);
  await button(panel(page), 'Chat settings').click();
  await expect(setting(page, 'agent')).toHaveAttribute('data-current', 'codex');
});
