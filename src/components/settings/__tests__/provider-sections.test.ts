import { describe, expect, it } from 'vitest';

import { providerSections } from '@/components/settings/provider-section';
import type { ProviderInfo } from '@/workbench/provider-list';

const row = (over: object) => ({ provider: 'one', name: 'One', cliName: 'One CLI', can: { settings: true }, ...over }) as ProviderInfo;

describe('the settings section of a provider', () => {
  it('has the name of its settings page, else of its program', () => {
    const sections = providerSections([row({}), row({ provider: 'two', settingsName: 'Two' })], 'Per account');
    expect(sections.map(({ id, label, hint }) => [id, label, hint])).toEqual([
      ['one', 'One CLI', 'Per account'],
      ['two', 'Two', 'Per account'],
    ]);
  });

  it('is left out when Atelier cannot show its settings', () => {
    expect(providerSections([row({ can: { settings: 'It has no settings.' } })], 'Per account')).toEqual([]);
  });
});
