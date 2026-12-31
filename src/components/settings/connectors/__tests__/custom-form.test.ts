/** A server of the list, as the fields of the custom form and back. */
import { describe, expect, it } from 'vitest';

import { draftOf, serverOf } from '@/components/settings/connectors/custom-form';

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
