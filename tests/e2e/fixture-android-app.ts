import { readFileSync } from 'node:fs';

import type { Page } from '@playwright/test';

/** What the Android app's window adds to the page, for tests in a browser. */

/** The version of the app that belongs to this build. */
export const VERSION = Number(readFileSync('android/app/build.gradle.kts', 'utf8').match(/versionCode = (\d+)/)![1]);

export interface Said { type: string; [field: string]: unknown }
type AppWindow = Window & { AtelierApp: { said: Said[]; hear: (message: object) => void } };

/** Adds `window.AtelierApp`, which takes messages and answers `status`. */
export async function insideTheApp(page: Page, status = { version: VERSION, notifications: 'on', background: true }): Promise<void> {
  await page.addInitScript((answer) => {
    const app = Object.assign(new EventTarget(), {
      said: [] as { type: string }[],
      hear: (message: object) => app.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) })),
      postMessage: (text: string) => {
        const message = JSON.parse(text) as { type: string };
        app.said.push(message);
        if (message.type === 'status') setTimeout(() => app.hear({ type: 'status', ...answer }));
      },
    });
    Object.assign(window, { AtelierApp: app });
  }, status);
}

/** The messages of the page to the app so far. */
export const messages = (page: Page): Promise<Said[]> => page.evaluate(() => (window as unknown as AppWindow).AtelierApp.said);
export const said = async (page: Page): Promise<string[]> => (await messages(page)).map((one) => one.type);
/** Sends the page a message of the app. */
export const hear = (page: Page, message: Said): Promise<void> => page.evaluate((what) => (window as unknown as AppWindow).AtelierApp.hear(what), message);
