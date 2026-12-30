import { describe, expect, it } from 'vitest';

import { providerSections } from '@/components/settings/provider-section';
import type { ProviderInfo } from '@/workbench/provider-list';

const row = (over: object) => ({ provider: 'one', name: 'One', cliName: 'One CLI', can: { settings: true }, ...over }) as ProviderInfo;

describe('the settings section of a provider', () => {
  it('has the name of the provider, and is also found by the name of its program', () => {
    const sections = providerSections([row({}), row({ provider: 'two', name: 'Two', cliName: 'Second CLI' })], new Map());
    expect(sections.map(({ id, label, group, words }) => [id, label, group, words])).toEqual([
      ['one', 'One', 'Providers', 'One CLI'],
      ['two', 'Two', 'Providers', 'Second CLI'],
    ]);
  });

  it('is left out when Atelier cannot show its settings', () => {
    expect(providerSections([row({ can: { settings: 'It has no settings.' } })], new Map())).toEqual([]);
  });
});
