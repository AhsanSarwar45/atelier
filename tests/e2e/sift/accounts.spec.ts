/** The optional YouTube and Bilibili accounts: scripts/sift-e2e.sh accounts */
import { button, expect, sift, SHOT, test } from './helpers';

const COOKIES = '# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t4102444800\tSID\tsecret-value\n';

/// given: Settings > Sift without any account
/// when: a YouTube account is added and removed
/// then: the warning that the account can be banned and the advice to use a separate one come before the input, nothing on the page shows the sign-in data afterwards, and Remove asks first
test('an account is added after its warning', async ({ page, request }) => {
  const api = await sift(request);
  await page.goto('/settings?section=sift&tab=accounts');
  const row = page.getByRole('group', { name: 'YouTube account' });
  await expect(row).toContainText('Not connected');
  await button(row, 'Connect').click();
  const dialog = page.getByRole('dialog', { name: 'Connect a YouTube account' });
  await expect(dialog).toContainText(/banned/);
  await expect(dialog).toContainText(/separate account/);
  await expect(dialog.getByRole('textbox')).toHaveCount(0);
  await page.screenshot({ path: SHOT('account-warning') });
  await button(dialog, 'Continue').click();
  await dialog.getByRole('textbox', { name: 'Cookies' }).fill(COOKIES);
  await button(dialog, 'Connect').click();
  await expect(row).toContainText('Connected');
  expect(await page.content()).not.toContain('secret-value');
  expect((await api.get('accounts')).youtube.added).toBe(true);
  await button(row, 'Disconnect').click();
  await button(page.getByRole('alertdialog'), 'Disconnect').click();
  await expect(row).toContainText('Not connected');
  expect((await api.get('accounts')).youtube.added).toBe(false);
});

/// given: the dialog for a Bilibili account
/// when: text that is not a cookie file is given
/// then: the dialog says what is expected and nothing is stored
test('a wrong cookie file is refused', async ({ page, request }) => {
  const api = await sift(request);
  await page.goto('/settings?section=sift&tab=accounts');
  await button(page.getByRole('group', { name: 'Bilibili account' }), 'Connect').click();
  const dialog = page.getByRole('dialog', { name: 'Connect a Bilibili account' });
  await button(dialog, 'Continue').click();
  await dialog.getByRole('textbox', { name: 'Cookies' }).fill('hello');
  await button(dialog, 'Connect').click();
  await expect(dialog.getByRole('alert')).toContainText(/Netscape/);
  expect((await api.get('accounts')).bilibili.added).toBe(false);
});
