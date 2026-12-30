// The tokens that were used.

export const NO_USAGE = { input: 0, output: 0, cached: 0, written: 0, thought: 0, total: 0 };

/** `sum` with what one answer of the model used. */
export function added(sum, usage) {
  const read = usage.cacheReadTokens ?? 0;
  const written = usage.cacheWriteTokens ?? 0;
  return {
    input: sum.input + usage.inputTokens,
    output: sum.output + usage.outputTokens,
    cached: sum.cached + read,
    written: sum.written + written,
    thought: sum.thought + (usage.reasoningTokens ?? 0),
    total: sum.total + (usage.totalTokens ?? usage.inputTokens + read + written + usage.outputTokens),
  };
}

/** The same, as ACP has the usage of a prompt. */
export const acpUsage = ({ input, output, cached, written, thought, total }) => ({
  inputTokens: input,
  outputTokens: output,
  totalTokens: total,
  thoughtTokens: thought,
  cachedReadTokens: cached,
  cachedWriteTokens: written,
});
