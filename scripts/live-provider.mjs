/**
 * The provider a smoke script opens its chat with: the one named by
 * `PROVIDER=<id>`, or the first one installed on this computer. Answers the
 * server's own description of it, so a script reads what the provider has
 * (its modes, its name) instead of knowing it.
 */
export async function liveProvider(api) {
  const answer = await fetch(`${api}/api/workbench/command`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ type: 'providers.list' }),
  });
  const { providers } = await answer.json();
  const asked = process.env.PROVIDER;
  const found = providers.find((one) => (asked ? one.provider === asked : one.available));
  if (!found) throw new Error(asked ? `no provider ${asked}` : 'no provider is installed');
  return found;
}
