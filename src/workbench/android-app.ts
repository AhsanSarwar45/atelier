/**
 * The page's side of Atelier's Android app (`android/`).
 *
 * The app shows this same page and adds one object to it, `window.AtelierApp`,
 * which carries messages as JSON text. In a browser the object is missing and
 * nothing here does anything.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';


import { useRouter } from '@/hooks/use-router';
import { request } from '@/lib/api';

/** What the app is called wherever it is named beside Atelier itself. */
export const ANDROID_APP = 'Atelier for Android';

/** The version of the app this page belongs to: `versionCode` in `android/app/build.gradle.kts`. */
export const ANDROID_APP_VERSION = 6;

/** The first version that puts a copy on the clipboard. An earlier one ignores the message. */
const COPIES_SINCE = 4;
/**
 * The longest copy sent to the app, in characters. Android refuses one of about
 * a megabyte, two bytes to a character.
 */
const LONGEST_COPY = 200_000;

/**
 * Where the server offers the app, when it was built with one. Inside the app a
 * link to it starts the update (`AppUpdate.kt`).
 */
export const ANDROID_APP_FILE = '/atelier.apk';

/** The first version that installs its own update. An earlier one opens the file in the phone's browser. */
const INSTALLS_SINCE = 6;
const APK_TYPE = 'application/vnd.android.package-archive';

export interface AndroidAppStatus {
  version: number;
  notifications: 'on' | 'off' | 'blocked';
  /** Whether Android lets the app run in the background without restriction. */
  background: boolean;
}

/** An action of the page's in Android's text selection menu. */
export type SelectionAction = 'quote' | 'copy-markdown';

/** The app has an icon for each side, which opens it where it was left. */
export type AppSide = 'atelier' | 'sift';

/** A place on the page, in CSS pixels. */
interface Box { x: number; y: number; width: number; height: number }

export type AndroidAppMessage =
  | { type: 'status' | 'switch-server' | 'enable-notifications' | 'notification-settings' | 'allow-background' }
  | { type: 'preferences'; needsAction: boolean; updates: boolean; off: string[] }
  /** A video, which moves into a window over other apps when the user leaves while it plays. `box` is where its image is on the page. */
  | { type: 'video'; playing: boolean; width: number; height: number; box?: Box }
  /** Where the thumbnail of the photo is that the app's camera just took, or no `box` when it was not attached. */
  | { type: 'photo'; box?: Box }
  /** Whether Sift is enabled on this server, and so has its icon. */
  | { type: 'sift'; enabled: boolean }
  /** What the icon of a side opens from now on. */
  | { type: 'left'; side: AppSide; href: string }
  /** What the text selection menu offers beside Android's own items. */
  | { type: 'selection'; actions: SelectionAction[] }
  /** Asks for a tap on the page, at a part of its width and height from 0 to 1. */
  | { type: 'tap'; x: number; y: number }
  /** Text for the clipboard. `html` is for an app that pastes formatted text. */
  | { type: 'copy'; text: string; html?: string }
  | { type: 'download'; url: string; name: string };

interface Bridge extends EventTarget {
  postMessage(text: string): void;
}

const bridge = () => (typeof window === 'undefined' ? undefined : (window as { AtelierApp?: Bridge }).AtelierApp);

/** Whether the app shows this page. A component that draws by it uses `useInsideAndroidApp`. */
export const insideAndroidApp = () => bridge() !== undefined;

/** Sends the app a message, and returns false in a browser. */
export function tellAndroidApp(message: AndroidAppMessage): boolean {
  const app = bridge();
  app?.postMessage(JSON.stringify(message));
  return app !== undefined;
}

/** The version of the app around this page, once it has said so. */
let appVersion = 0;

/**
 * Puts a copy on the phone's clipboard through the app, and returns false where
 * the page has to do it. The app can write to the clipboard on a plain http
 * address and without a press on the page, where a browser refuses both.
 */
export function copyWithAndroidApp(text: string, html?: string): boolean {
  if (appVersion < COPIES_SINCE || text.length + (html?.length ?? 0) > LONGEST_COPY) return false;
  return tellAndroidApp({ type: 'copy', text, html });
}

/** How many frames a new attachment may take to be drawn. */
const FRAMES_TO_DRAW = 30;

/**
 * Tells the app where the photo its camera took is on the page, once its
 * thumbnail is drawn. The app holds the photo until then, and shrinks it into
 * that place.
 */
export async function tellPhotoPlace(attachment: string | undefined): Promise<void> {
  if (!insideAndroidApp()) return;
  let thumbnail: Element | null = null;
  for (let frame = 0; attachment && !thumbnail && frame < FRAMES_TO_DRAW; frame += 1) {
    await new Promise(requestAnimationFrame);
    thumbnail = document.querySelector(`[data-attachment="${attachment}"]`);
  }
  await thumbnail?.querySelector('img')?.decode().catch(() => undefined);
  const place = thumbnail?.getBoundingClientRect();
  tellAndroidApp({ type: 'photo', box: place && { x: place.x, y: place.y, width: place.width, height: place.height } });
}

/** Opens the app's list of servers. */
export const switchServer = () => void tellAndroidApp({ type: 'switch-server' });

/** Whether the page is shown by the app. The first render is made without a browser, so it says no. */
export function useInsideAndroidApp(): boolean {
  const [inside, setInside] = useState(false);
  useEffect(() => setInside(insideAndroidApp()), []);
  return inside;
}

type AppSays =
  | ({ type: 'status' } & AndroidAppStatus)
  | { type: 'open'; href: string }
  /** How the update of the app goes. `progress` is from 0 to 1, once it is known. */
  | { type: 'update'; phase: 'downloading' | 'downloaded' | 'failed'; progress?: number }
  /** The icon of a side was pressed, which was left at `href`. */
  | { type: 'side'; side: AppSide; href: string }
  /** The app is that window now, or no longer. */
  | { type: 'floating'; floating: boolean }
  /** What the user pressed in it. */
  | { type: 'playback'; play: boolean }
  /** What the user pressed in the text selection menu. */
  | { type: 'selection'; action: SelectionAction };

/** Hears the app's messages until the returned function is called. */
export function hearAndroidApp(hear: (said: AppSays) => void): () => void {
  const app = bridge();
  const listen = (event: Event) => {
    const said = JSON.parse((event as MessageEvent<string>).data) as AppSays;
    if (said.type === 'status') appVersion = said.version;
    hear(said);
  };
  app?.addEventListener('message', listen);
  return () => app?.removeEventListener('message', listen);
}

/** What Android allows the app, kept up to date while the user changes it. */
export function useAndroidAppStatus(): AndroidAppStatus | null {
  const [status, setStatus] = useState<AndroidAppStatus | null>(null);
  useEffect(() => {
    const stop = hearAndroidApp(({ type, ...said }) => { if (type === 'status') setStatus(said as AndroidAppStatus); });
    const ask = () => { if (!document.hidden) tellAndroidApp({ type: 'status' }); };
    document.addEventListener('visibilitychange', ask);
    ask();
    return () => {
      stop();
      document.removeEventListener('visibilitychange', ask);
    };
  }, []);
  return status;
}

/** Opens the page of a notification selected in the app, without loading Atelier again. */
export function OpenFromAndroidApp() {
  const router = useRouter();
  useEffect(() => {
    const stop = hearAndroidApp((said) => { if (said.type === 'open') router.push(said.href); });
    // The app answers only a page it has heard from.
    tellAndroidApp({ type: 'status' });
    return stop;
  }, [router]);
  return null;
}

/** Whether this server has the app to download, or null until it is known. Not checked while `check` is false. */
export function useAndroidAppFile(check = true): boolean | null {
  const [included, setIncluded] = useState<boolean | null>(null);
  useEffect(() => {
    if (!check) return;
    let current = true;
    request(ANDROID_APP_FILE, { method: 'HEAD' })
      .then((answer) => { if (current) setIncluded(answer.ok && answer.headers.get('content-type') === APK_TYPE); })
      .catch(() => undefined);
    return () => { current = false; };
  }, [check]);
  return included;
}

export interface AndroidAppUpdate {
  running: number;
  latest: number;
  /** Whether the user has to install the file from the browser's downloads. */
  byHand: boolean;
  /** How much of it is downloaded, from 0 to 1, or null while that is not known. */
  progress: number | null;
  downloading: boolean;
  failed: boolean;
}

export const ANDROID_APP_FAILED = "Couldn't download the update";
/** For an app that leaves the installation to the browser, which shows a blank page and a message that soon disappears. */
export const INSTALL_BY_HAND = 'Your browser downloads atelier.apk. Open it there to install it.';

export const androidAppProgress = ({ progress }: AndroidAppUpdate) =>
  progress === null ? 'Downloading' : `Downloading — ${Math.round(progress * 100)}%`;

/** The newer version of the app around this page that this server has, or null when there is none. */
export function useAndroidAppUpdate(): AndroidAppUpdate | null {
  const running = useAndroidAppStatus()?.version ?? ANDROID_APP_VERSION;
  const outdated = running < ANDROID_APP_VERSION;
  const included = useAndroidAppFile(outdated);
  const [said, setSaid] = useState<{ phase?: string; progress?: number }>({});
  useEffect(() => hearAndroidApp((one) => { if (one.type === 'update') setSaid(one); }), []);
  if (!outdated || !included) return null;
  return {
    running,
    latest: ANDROID_APP_VERSION,
    byHand: running < INSTALLS_SINCE,
    progress: said.progress ?? null,
    downloading: said.phase === 'downloading',
    failed: said.phase === 'failed',
  };
}

/** Whether to offer the app here: in a browser on Android, when this server has it. */
export function useAndroidAppOffer(): boolean {
  const [android, setAndroid] = useState(false);
  useEffect(() => setAndroid(bridge() === undefined && navigator.userAgent.includes('Android')), []);
  return useAndroidAppFile(android) === true;
}

/** Sends every device a test notification; `text` says how that went. */
export function useTestNotification() {
  const [state, setState] = useState<{ busy: boolean; text: string | null }>({ busy: false, text: null });
  const send = useCallback(async () => {
    setState({ busy: true, text: null });
    const text = await request('/api/push/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' })
      .then(async (answer) => {
        if (!answer.ok) throw new Error(await answer.text());
        return ((await answer.json()) as { sent: number }).sent > 0 ? 'Sent' : 'No device is connected';
      })
      .catch(() => "Couldn't send the test notification");
    setState({ busy: false, text });
  }, []);
  return { ...state, send };
}
