// Say which exact model each row of the Model menu runs.
//
// The CLI resolves every row to an exact model, and an alias such as `opus`
// moves to a newer one with a CLI update. Upstream reads that `resolvedModel`
// only to describe the recommended row, so a client that keeps a row's value
// cannot tell that the row now runs another model. Each row carries it in
// `_meta`, and a row the CLI does not resolve carries nothing.
export function patchClaudeModelIdentity(source) {
  const named = `              value: m.modelId,
              name: m.name,
              description: namedMatch?.displayName ?? resolvedModel,
`;
  const plain = '        return { value: m.modelId, name: m.name, description: m.description ?? undefined };\n';
  if (source.split(named).length !== 2 || source.split(plain).length !== 2) {
    throw new Error('Claude model identity anchors changed; audit the model identity patch');
  }
  return source
    .replace(named, () => `${named}              _meta: { resolvedModel },\n`)
    .replace(plain, () => `        const exactModel = modelInfos.find((mi) => mi.value === m.modelId)?.resolvedModel;
        return {
          value: m.modelId,
          name: m.name,
          description: m.description ?? undefined,
          ...(exactModel ? { _meta: { resolvedModel: exactModel } } : {}),
        };
`);
}
