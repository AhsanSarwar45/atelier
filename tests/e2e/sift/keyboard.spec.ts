/** Sift without a mouse: scripts/sift-e2e.sh keyboard */
import { button, card, cards, expect, player, playing, sift, test, watch } from './helpers';

/// given: For you with two videos
/// when: only the keyboard is used to change the section, open a video, open and close the chat, and go back
/// then: every step works, the focused control always has a visible mark, and closing the panel returns the focus to its button
test('Sift works with the keyboard alone', async ({ page, request }) => {
  await sift(request, { keys000001: { level: 80 }, keys000002: { level: 70 } });
  await page.goto('/sift');
  await expect(cards(page)).toHaveCount(2);
  const focusOn = async (what: ReturnType<typeof button>) => {
    for (let step = 0; step < 60; step += 1) {
      if (await what.evaluate((one) => one === document.activeElement || one.contains(document.activeElement))) return;
      await page.keyboard.press('Tab');
      expect(await page.evaluate(() => {
        const one = document.activeElement;
        if (!one || one === document.body) return true;
        const style = getComputedStyle(one);
        return style.outlineStyle !== 'none' || style.boxShadow !== 'none' || one.tagName === 'IFRAME';
      }), 'the focus is visible').toBe(true);
    }
    throw new Error(`Tab never reaches ${what}`);
  };
  await focusOn(page.getByRole('tab', { name: 'For you' }));
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/view=all/);
  await focusOn(card(page, 'Video keys000001').getByRole('link').first());
  await page.keyboard.press('Enter');
  await playing(page);
  await focusOn(button(page, 'Chat'));
  await page.keyboard.press('Enter');
  await expect(page.getByRole('complementary', { name: 'Chat' }).getByRole('textbox')).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(button(page, 'Chat')).toBeFocused();
  await page.goBack();
  await expect(page).toHaveURL(/view=all/);
});

/// given: For you with three videos
/// when: the second is disliked with the keyboard: Tab to its actions, the arrow keys to Dislike, and Enter
/// then: the actions are one stop of the Tab key, and the focus goes on to the card that took the place
test('the focus stays in the list when a card leaves it', async ({ page, request }) => {
  await sift(request, { keys000001: { level: 90 }, keys000002: { level: 70 }, keys000003: { level: 50 } });
  await page.goto('/sift');
  await expect(cards(page)).toHaveCount(3);
  const actions = card(page, 'Video keys000002').getByRole('toolbar').getByRole('button');
  await actions.first().focus();
  for (const name of ['Like', 'Dislike']) {
    await page.keyboard.press('ArrowRight');
    await expect(button(card(page, 'Video keys000002'), name)).toBeFocused();
  }
  await page.keyboard.press('Tab');
  await expect(card(page, 'Video keys000003').getByRole('link').first()).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await page.keyboard.press('Enter');
  await expect(cards(page)).toHaveCount(2);
  await expect(card(page, 'Video keys000003').getByRole('link').first()).toBeFocused();
});

/// given: a video in full screen with the speed menu open
/// when: Escape is pressed twice
/// then: the first press closes the menu, and the second leaves full screen
test('Escape closes one layer at a time', async ({ page, request }) => {
  await sift(request, { layers0001: { level: 80 } });
  await watch(page, 'layers0001');
  await button(player(page), 'Full screen').click();
  const fills = async () => (await player(page).boundingBox())!.height === page.viewportSize()!.height;
  await expect.poll(fills).toBe(true);
  await button(player(page), 'Speed').click();
  await expect(page.getByRole('menu')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);
  expect(await fills()).toBe(true);
  await page.keyboard.press('Escape');
  await expect.poll(fills).toBe(false);
});
