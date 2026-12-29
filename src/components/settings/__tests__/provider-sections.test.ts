import { describe, expect, it } from 'vitest';

import { providerSections } from '@/components/settings/provider-section';
import type { ProviderInfo } from '@/workbench/provider-list';

const row = (over: object) => ({ provider: 'one', name: 'One', cliName: 'One CLI', can: { settings: true }, ...over }) as ProviderInfo;

describe('the settings section of a provider', () => {
  it('has the name of its settings page, else of its program', () => {
    const sections = providerSections([row({}), row({ provider: 'two', settingsName: 'Two' })], new Map());
    expect(sections.map(({ id, label, group }) => [id, label, group])).toEqual([
      ['one', 'One CLI', 'Providers'],
      ['two', 'Two', 'Providers'],
    ]);
  });

  it('is left out when Atelier cannot show its settings', () => {
    expect(providerSections([row({ can: { settings: 'It has no settings.' } })], new Map())).toEqual([]);
  });
});
