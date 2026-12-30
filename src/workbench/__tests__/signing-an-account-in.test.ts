import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

const screen = readFileSync('src/workbench/accounts-settings.tsx', 'utf8');
// The sign-in dialog itself, shared by the Accounts screen and a chat's
// "Sign in to continue" notice (bw-lep5.1).
const signing = readFileSync('src/workbench/sign-in-dialog.tsx', 'utf8');

describe('the accounts screen', () => {
  it('asks for a name only once the user has asked to add one', () => {
    // The name box used to sit under every list, on a screen where most
    // people have one account and are not naming a second one today.
    expect(screen).toContain('data-testid="account-new-dialog"');
    expect(screen).toContain('setNaming(provider)');
    expect(screen).not.toContain('Name this ${providerName(provider)} account');
  });

  it('says nothing it can show instead', () => {
    // A dialog whose buttons are the instruction does not also need a
    // sentence describing them; the description stays for a screen reader.
    expect(signing).toContain('<DialogDescription className="sr-only">');
    expect(signing).not.toContain('Open this page and sign in to');
    expect(signing).not.toContain('Paste the code that page gave you');
  });

  it('keeps the code box behind the sentence that offers it', () => {
    // Claude's page signs the user in by itself and hands nothing back, so
    // a code box drawn up front sends them looking for a code.
    expect(signing).toContain("state === 'paste-the-code' && !entering");
    expect(signing).toContain('Enter a sign-in code');
    expect(screen).toContain('useSignIn(');
  });
});
