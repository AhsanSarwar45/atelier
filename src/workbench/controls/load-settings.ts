import type { TranscriptItem } from '@/workbench/fold';

type SettingsPage = typeof import('./settings-page').SettingsPageControl;

let page: SettingsPage | undefined;
let pending: Promise<SettingsPage> | undefined;

export function loadedSettingsPage() {
  return page;
}

export function loadSettingsPage() {
  return pending ??= import('./settings-page')
    .then(module => page = module.SettingsPageControl)
    .catch(error => {
      pending = undefined;
      throw error;
    });
}

/** Load the settings screens only when a transcript includes an embedded control. */
export function prepareSettings(items: TranscriptItem[]) {
  if (page) return;
  const needed = items.some(item => {
    const widgets = item.kind === 'message' ? item.widgets : item.kind === 'tool' ? item.presented : undefined;
    return widgets?.some(widget => widget.type === 'control');
  });
  if (!needed) return;
  // A slow or missing chunk must not block access to older messages.
  return new Promise<void>(resolve => {
    const timer = setTimeout(resolve, 250);
    const finish = () => {
      clearTimeout(timer);
      resolve();
    };
    void loadSettingsPage().then(finish, finish);
  });
}
