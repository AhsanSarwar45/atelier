import { readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import type { ProviderSchema } from '@/components/settings/provider-schema';

/** The settings of every provider that has some, as its adapter's file holds them. */
const ADAPTERS = resolve(__dirname, '../../../../server/src/provider_cli');
const schemas = readdirSync(ADAPTERS, { withFileTypes: true }).flatMap((entry) => {
  if (!entry.isDirectory()) return [];
  try {
    return [{ id: entry.name, schema: JSON.parse(readFileSync(resolve(ADAPTERS, entry.name, 'settings.json'), 'utf8')) as ProviderSchema }];
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return [];
    throw error;
  }
});
const settingsOf = (schema: ProviderSchema) =>
  schema.pages.flatMap((page) => page.groups.flatMap((group) => group.settings.map((setting) => ({ page, group, setting }))));

describe('provider setting descriptions', () => {
  it('finds the settings of more than one provider', () => {
    expect(schemas.length).toBeGreaterThan(1);
  });

  it('does not offer a competing native output-style control', () => {
    for (const { id, schema } of schemas) {
      expect(settingsOf(schema).some(({ setting }) => setting.key === 'outputStyle'), id).toBe(false);
    }
  });

  it('explains every setting beside its control', () => {
    for (const { id, schema } of schemas) {
      for (const { page, group, setting } of settingsOf(schema)) {
        expect(setting.description.trim(), `${id}: ${page.label} / ${group.title} / ${setting.label}`).not.toBe('');
      }
    }
  });
});
