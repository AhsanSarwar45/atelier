/**
 * The two steps of a sign-in in the browser: the page to open, and the field
 * for the code that page hands out. An account and an MCP server are signed in
 * to with the same ones. A sign-in that asks for something else, such as an API
 * key, uses the same field.
 */
'use client';

import { useEffect, useId, useRef, useState } from 'react';

import { ExternalLink } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { toast } from '@/hooks/use-toast';
import { COPY_REFUSED, copyText } from '@/lib/clipboard';
import type { SignInAsks } from '@/workbench/protocol';

/** The page to sign in on. Its address is long, so it is opened or copied and not drawn. */
export function SignInPage({ url }: { url: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="flex items-center gap-2">
      <Button asChild size="sm">
        <a href={url} target="_blank" rel="noreferrer" data-testid="account-signin-url" data-url={url}>
          <ExternalLink className="mr-1 h-3.5 w-3.5" />
          Open the sign-in page
        </a>
      </Button>
      <Button
        variant="outline"
        size="sm"
        onClick={() => {
          void copyText(url).then((done) => (done ? setCopied(true) : toast(COPY_REFUSED)));
        }}
        data-testid="account-signin-copy"
      >
        {copied ? 'Copied' : 'Copy link'}
      </Button>
    </div>
  );
}

/** What was entered is being checked. */
export function SigningIn() {
  return (
    <p role="status" className="flex items-center gap-2 text-sm text-t-secondary" data-testid="signing-in">
      <Spinner size="xs" />
      Signing in…
    </p>
  );
}

/**
 * The field for the code. The code stays in it while it is verified, and can be
 * corrected when it is refused. A secret cannot be read there, so a refused one
 * is entered again.
 */
export function SignInCodeField({
  asks = null,
  verifying,
  refused,
  onSubmit,
}: {
  /** What to enter, where that is no code from the page. */
  asks?: SignInAsks | null;
  verifying: boolean;
  /** Why the last code was refused. */
  refused: string | null;
  onSubmit: (code: string) => void;
}) {
  const [code, setCode] = useState('');
  const field = useRef<HTMLInputElement>(null);
  const box = useId();
  const reason = useId();
  const secret = asks?.secret ?? false;
  // A disabled field loses the focus, so a refused code is given it back.
  useEffect(() => {
    if (verifying) return;
    if (secret) setCode('');
    field.current?.focus();
    field.current?.select();
  }, [verifying, secret]);
  const submit = () => {
    if (!verifying && code.trim()) onSubmit(code.trim());
  };
  return (
    <div className="space-y-2">
      {asks && (
        <label htmlFor={box} className="block text-sm font-medium text-t-primary">
          {asks.label}
        </label>
      )}
      <div className="flex items-center gap-2">
        <Input
          ref={field}
          id={box}
          type={secret ? 'password' : 'text'}
          value={code}
          onChange={(e) => setCode(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') submit();
          }}
          disabled={verifying}
          placeholder={asks?.placeholder ?? 'Paste sign-in code'}
          aria-label={asks ? undefined : 'Sign-in code'}
          aria-invalid={!verifying && refused ? true : undefined}
          aria-describedby={!verifying && refused ? reason : undefined}
          autoComplete="off"
          spellCheck={false}
          className="flex-1 font-mono"
          data-testid="account-signin-code"
        />
        <Button size="sm" disabled={verifying || !code.trim()} onClick={submit}>
          Submit
        </Button>
      </div>
      {verifying && <SigningIn />}
      {!verifying && refused && (
        <p id={reason} role="alert" className="break-words text-sm text-danger" data-testid="account-signin-refused">
          {refused}
        </p>
      )}
      {asks?.link && (
        <Button asChild mode="link" variant="dim" underlined="solid" size="sm">
          <a href={asks.link.url} target="_blank" rel="noreferrer">
            {asks.link.label}
            <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
          </a>
        </Button>
      )}
    </div>
  );
}
