/** A server of the list, as the fields of the custom form and back. */
import { describe, expect, it } from 'vitest';

import { draftOf, serverOf } from '@/components/settings/connectors/custom-form';
import { readPasted } from '@/components/settings/connectors/pasted';

const url = 'https://tools.example.com/mcp';

describe('a server that says what it does not work without', () => {
  it('waits for the header with its key', () => {
    const draft = draftOf({ name: 'Tools', url }, [{ name: 'x-api-key', description: 'From your profile' }]);
    expect(draft.headers).toEqual([{ name: 'x-api-key', value: '', required: true, hint: 'From your profile' }]);
    expect(serverOf(draft)).toBeNull();
    const filled = { ...draft, headers: [{ ...draft.headers[0], value: 'k' }] };
    expect(serverOf(filled)).toEqual({ name: 'Tools', url, headers: { 'x-api-key': 'k' } });
  });

  it('offers the Authorization header, and can be signed in to without it', () => {
    const draft = draftOf({ name: 'Tools', url }, [{ name: 'Authorization' }]);
    expect(draft.headers[0].name).toBe('Authorization');
    expect(serverOf(draft)).toEqual({ name: 'Tools', url, headers: {} });
  });
});

describe('the command of a pasted server', () => {
  it.each([
    ['/Applications/My App.app/Contents/MacOS/server', ['--mcp']],
    ['C:\\tools\\srv.exe', ['--root', 'C:\\My Files']],
    ["/opt/it's/server", []],
    ['npx', ['-y', 'some-server']],
  ])('is connected as it was written: %s', (command, args) => {
    const [server] = readPasted(JSON.stringify({ mcpServers: { x: { command, args } } }));
    expect(serverOf(draftOf(server!))).toEqual({ name: 'x', command, args, env: {} });
  });
});
