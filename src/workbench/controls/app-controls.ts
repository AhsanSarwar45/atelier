/**
 * The app's controls, for the providers the server runs.
 *
 * The list the screens are built with (`controls.generated.ts`) names no
 * provider. A settings page that each provider has is there once, and a param
 * that takes a provider says what that provider must be able to do.
 */
import type { AppControl, ListedControl } from '@/workbench/controls/types';
import { LISTED_CONTROLS } from '@/workbench/controls.generated';
import type { Provider } from '@/workbench/protocol';
import { providerInfo, providerList, providerName, providersThatCan, type ProviderInfo, type ProviderList } from '@/workbench/provider-list';

const PROVIDER = '{provider}';

/** What a provider's settings page changes, as the server says it (controls.rs `on_the_page`). */
function onThePage({ can }: ProviderInfo, ofProject: boolean): string {
  const parts = [
    can.defaults === true && 'defaults',
    // Those of a project are on one page for every provider.
    !ofProject && 'connectors',
    can.plugins === true && 'plugins',
  ].filter((part) => part !== false);
  const last = parts.pop() ?? 'settings';
  return parts.length ? `${parts.join(', ')} and ${last}` : last;
}

function filled(control: ListedControl, { providers, read }: ProviderList, own?: Provider): AppControl {
  const { can: _, ...listed } = control;
  const info = providerInfo(providers, own);
  const fill = (text: string, provider = own) => text
    .replaceAll(PROVIDER, provider ?? '')
    .replaceAll('{page}', providerName(providers, own))
    .replaceAll('{parts}', info ? onThePage(info, control.id.startsWith('project-')) : 'settings');
  const params = control.params.map(({ can, ...param }) => {
    // Any provider will do until the server has said which there are.
    if (!can || read !== 'ready') return param;
    return { ...param, values: providersThatCan(providers, can).map((entry) => entry.provider) };
  });
  const example = Object.entries(control.example).map(([name, value]) =>
    [name, fill(value, params.find((param) => param.name === name)?.values?.[0])] as const);
  return {
    ...listed,
    id: fill(control.id),
    title: fill(control.title),
    summary: fill(control.summary),
    // What is left in it are its params, which `controlLink` fills in.
    link: own ? fill(control.link) : control.link,
    params,
    example: Object.fromEntries(example),
    actions: control.actions.map((action) => ({ ...action, command: fill(action.command) })),
  };
}

/** Every control, a provider's page once for each provider that has one. */
export function appControls(list: ProviderList = providerList()): AppControl[] {
  return LISTED_CONTROLS.flatMap((control) => control.can
    ? providersThatCan(list.providers, control.can).map((entry) => filled(control, list, entry.provider))
    : filled(control, list));
}

/** The control with this id. Until the server has said which providers there are, any provider has its page. */
export function appControl(id: unknown, list: ProviderList = providerList()): AppControl | undefined {
  const known = appControls(list).find((control) => control.id === id);
  if (known || list.read === 'ready' || typeof id !== 'string') return known;
  const page = LISTED_CONTROLS.find((control) => control.can && id.startsWith(control.id.replace(PROVIDER, '')));
  return page && filled(page, list, id.slice(page.id.length - PROVIDER.length));
}
