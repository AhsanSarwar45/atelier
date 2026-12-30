/** Sift's switch in Settings: scripts/sift-e2e.sh switch */
import { insideTheApp, messages } from '../fixture-android-app';
import { alert, asked, button, cards, expect, oldVideos, sift, test, untouched, world } from './helpers';
import { appPages, settingsHref } from '../../../src/components/settings/settings-map';

/// given: a new install, where Sift is disabled
/// when: Atelier's pages and /sift are opened
/// then: there is no Sift in the menu, no page loads any of its code, and /sift says that it is disabled and links to its settings
test('a disabled Sift adds nothing to any page', async ({ page, request }) => {
  await untouched(request);
  const code: Promise<string>[] = [];
  page.on('response', (answer) => { if (answer.url().includes('/_next/static/')) code.push(answer.text().catch(() => '')); });
  for (const address of ['/', '/settings', '/settings?section=sift']) {
    await page.goto(address);
    await page.waitForLoadState('networkidle');
    await expect(page.getByRole('link', { name: 'Sift', exact: true })).toHaveCount(0);
  }
  await expect(page.getByRole('switch', { name: 'Enable Sift' })).not.toBeChecked();
  expect((await Promise.all(code)).filter((text) => text.includes('/api/sift/')).length, 'files with Sift’s code').toBe(0);
  await page.goto('/sift');
  await expect(page.getByText('Sift is disabled')).toBeVisible();
  await page.getByRole('link', { name: 'Open settings' }).click();
  await expect(page).toHaveURL(/section=sift/);
  // Atelier itself reads the usage of every account while one of its pages is open.
  expect((await asked({})).filter(({ kind }) => kind !== 'usage'), 'requests to the outside').toEqual([]);
});

/// given: the Android app and a new install
/// when: Sift is enabled and disabled again
/// then: the app is told each time, for Sift's icon, and gets no address of Sift
test('the Android app knows whether Sift is enabled', async ({ page, request }) => {
  const api = await untouched(request);
  await insideTheApp(page);
  await page.goto('/');
  const told = async () => (await messages(page)).filter((one) => one.type === 'sift').map((one) => one.enabled);
  await expect.poll(told).toEqual([false]);
  await api.put('/api/settings/sift', { enabled: true });
  await expect.poll(told).toEqual([false, true]);
  await api.put('/api/settings/sift', { enabled: false });
  await expect.poll(told).toEqual([false, true, false]);
  expect((await messages(page)).filter((one) => one.type === 'left')).toEqual([{ type: 'left', side: 'atelier', href: '/' }]);
});

/// given: Settings > Sift
/// when: the switch is pressed and the download is confirmed
/// then: a dialog first states the download size, the disk space and the scoring AI, nothing is downloaded before the confirmation, progress is shown, and Sift appears in the menu
test('enabling states the size and the scoring AI first', async ({ page, request }) => {
  const api = await untouched(request, { pace: { recognition: 1_500_000 } });
  await page.goto('/settings?section=sift');
  await page.getByRole('switch', { name: 'Enable Sift' }).click();
  const dialog = page.getByRole('dialog', { name: 'Enable Sift' });
  await expect(dialog).toContainText(/Download\D*\d+(\.\d+)? (MB|GB)/);
  await expect(dialog).toContainText(/Disk space\D*\d+(\.\d+)? (MB|GB)/);
  await expect(dialog.getByRole('combobox', { name: 'Model' })).toContainText('Opus');
  expect((await asked({ kind: 'http' })).filter((one) => String(one.path).startsWith('/files/')), 'downloads before the confirmation').toEqual([]);
  await button(dialog, 'Enable').click();
  await expect(page.getByRole('progressbar', { name: /Downloading/ })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Sift', exact: true })).toBeVisible();
  await expect.poll(async () => (await api.get('status')).install.state, { timeout: 30_000 }).toBe('ready');
  await expect(page.getByRole('progressbar', { name: /Downloading/ })).toHaveCount(0);
  expect((await api.get('settings')).ai.scoring).toMatchObject({ provider: 'claude', model: 'opus' });
});

/// given: Sift enabled
/// when: each tab of Settings > Sift is opened
/// then: every Sift setting the settings search lists is on its tab
test('every Sift setting in the settings search is on its tab', async ({ page, request }) => {
  await sift(request, {});
  for (const { id, settings = [] } of appPages().find((one) => one.id === 'sift')!.tabs!) {
    await page.goto(settingsHref('app', { page: 'sift', tab: id }));
    for (const { label } of settings) await expect(page.getByTestId('settings-body').getByText(label, { exact: true }).first(), `${id}: ${label}`).toBeVisible();
  }
});

/// given: a download with the wrong content
/// when: Sift is enabled, and the server then has the right file
/// then: Settings names the reason, and Try again finishes the installation
test('a failed download can be tried again', async ({ page, request }) => {
  const api = await untouched(request, { corrupt: ['voice'] });
  await api.put('/api/settings/sift', { enabled: true });
  await page.goto('/settings?section=sift');
  await expect(alert(page)).toContainText(/checksum/i, { timeout: 30_000 });
  await world({ corrupt: [] });
  await button(page, 'Try again').click();
  await expect(alert(page)).toHaveCount(0, { timeout: 30_000 });
  expect((await api.get('status')).install.state).toBe('ready');
});

/// given: Sift with a scored video
/// when: it is disabled, and its data is deleted
/// then: the menu entry disappears without a reload, deleting asks first and states the size and the number of chats, Cancel keeps the data, and Delete removes it
test('deleting the data asks first', async ({ page, request }) => {
  const api = await sift(request, { deleted0001: { level: 70 } });
  await page.goto('/settings?section=sift');
  await expect(page.getByRole('link', { name: 'Sift', exact: true })).toBeVisible();
  await page.getByRole('switch', { name: 'Enable Sift' }).click();
  await expect(page.getByRole('link', { name: 'Sift', exact: true })).toHaveCount(0);
  await button(page, 'Delete data').click();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText(/\d+(\.\d+)? (KB|MB|GB)/);
  await expect(dialog).toContainText('0 chats');
  await button(dialog, 'Cancel').click();
  expect((await api.get('/api/settings/sift')).data.bytes).toBeGreaterThan(0);
  await button(page, 'Delete data').click();
  await button(dialog, 'Delete').click();
  await expect.poll(async () => (await api.get('/api/settings/sift')).data.bytes).toBe(0);
});

/// given: the old Sift app's folder with two YouTube videos and one from Bilibili
/// when: Import is pressed in Settings > Sift
/// then: the result states the numbers of each site, and the videos are listed; without the folder there is no such button
test('the import states what it moved', async ({ page, request }) => {
  await sift(request);
  await page.goto('/settings?section=sift');
  await expect(page.getByRole('switch', { name: 'Enable Sift' })).toBeChecked();
  await expect(button(page, 'Import from the old Sift app')).toHaveCount(0);
  oldVideos({ moved00001: { level: 80 }, moved00002: { level: 60 }, BVmoved0001: { platform: 'bilibili', level: 70, creator: 'bl:77' } });
  await page.reload();
  await button(page, 'Import from the old Sift app').click();
  await expect(page.getByText(/2 YouTube videos.*1 Bilibili video/)).toBeVisible({ timeout: 30_000 });
  await page.goto('/sift?view=all');
  await expect(cards(page)).toHaveCount(3);
});
