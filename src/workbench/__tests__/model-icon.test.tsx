import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { ModelIcon } from '@/workbench/model-icon';
import { makerOf } from '@/workbench/model-names';
import { providerList } from '@/workbench/provider-list';

const { makers } = providerList();

describe('who made a model', () => {
  it.each([
    ['ollama::Qwen3.8 IQ3', 'qwen'],
    ['openai-compatible::Qwen3.8 Q3_K_XL', 'qwen'],
    ['ollama::gemma-26B', 'google'],
    ['ollama::DeepSeek-9B', 'deepseek'],
    ['openai-compatible::gpt-oss-20b', 'openai'],
  ] as const)('reads the maker of %s from its id', (model, maker) => {
    expect(makerOf(makers, model)?.id).toBe(maker);
  });

  it('does not invent a publisher for an unknown alias', () => {
    expect(makerOf(makers, 'my-finetune')).toBeUndefined();
    render(<ModelIcon model="my-finetune" />);
    expect(screen.getByRole('img', { name: 'Model' })).toBeInTheDocument();
  });

  it('prefers what the provider says of the model', () => {
    render(<ModelIcon model="private-alias" identity="qwen" />);
    expect(screen.getByRole('img', { name: 'Qwen' })).toBeInTheDocument();
  });
});
