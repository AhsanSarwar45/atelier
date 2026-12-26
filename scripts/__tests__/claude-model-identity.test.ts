import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

import { patchClaudeModelIdentity } from '../claude-model-identity.mjs';

// The Model option of buildConfigOptions, verbatim from claude-agent-acp 0.73.0.
const original = readFileSync(resolve('scripts/__tests__/fixtures/claude-model-options.ts.txt'), 'utf8');

type Row = { value: string; name: string; description?: string; _meta?: { resolvedModel?: string } };

function modelRows(infos: { value: string; displayName: string; resolvedModel?: string }[]): Row[] {
  const compiled = ts.transpileModule(patchClaudeModelIdentity(original), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText;
  const exports: Record<string, (...args: unknown[]) => { id?: string; options?: Row[] }[]> = {};
  new Function('exports', 'SessionModeManager', 'MODEL_CONFIG_ID', 'DEFAULT_AGENT_ID', compiled)(exports, { configOption: () => ({ id: 'mode' }) }, 'model', 'default');
  const models = { currentModelId: 'default', availableModels: infos.map((info) => ({ modelId: info.value, name: info.displayName })) };
  return exports.buildConfigOptions({}, models, infos).find((option) => option.id === 'model')!.options!;
}

describe('the exact model behind each Claude model row', () => {
  it('names it for an alias and for the recommended row', () => {
    const rows = modelRows([
      { value: 'default', displayName: 'Default (recommended)', resolvedModel: 'claude-opus-5-5' },
      { value: 'opus', displayName: 'Opus 5.6', resolvedModel: 'claude-opus-5-6' },
      { value: 'claude-opus-5-5', displayName: 'Opus 5.5', resolvedModel: 'claude-opus-5-5' },
    ]);
    expect(rows.map((row) => row._meta?.resolvedModel)).toEqual(['claude-opus-5-5', 'claude-opus-5-6', 'claude-opus-5-5']);
    expect(rows[0].description).toBe('Opus 5.5');
  });

  it('claims nothing for a row the CLI does not resolve', () => {
    expect(modelRows([{ value: 'private', displayName: 'Private' }])[0]._meta?.resolvedModel).toBeUndefined();
  });

  it('refuses changed upstream anchors', () => {
    expect(() => patchClaudeModelIdentity('changed')).toThrow('anchors changed');
  });
});
