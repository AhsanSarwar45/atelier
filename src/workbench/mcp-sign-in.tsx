/**
 * Signing in to an MCP server. Most providers' own command opens the page and
 * hears from the browser when it is done. Others need the code the page gives,
 * which is entered in the dialog here.
 */
'use client';

import { useEffect, useRef, useState } from 'react';

import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import type { McpServer, McpServerList, McpSignInStarted, Provider, SettingsScope } from '@/workbench/protocol';
import { SignInCodeField, SignInPage } from '@/workbench/sign-in-code-field';
import { sendCommand } from '@/workbench/use-session';

type Where = { provider: Provider } & SettingsScope;

interface Signing {
  where: Where;
  id: string;
  name: string;
  url: string;
}

/**
 * `start` answers what the server said; with `asksForCode` the dialog is open
 * and nothing is left to do. `onSignedIn` is given the servers as they are
 * after a code signed one in.
 */
export function useMcpSignIn(onSignedIn: (listed: McpServerList, name: string) => void) {
  const [signing, setSigning] = useState<Signing | null>(null);
  const opener = useRef<Element | null>(null);

  const start = async (where: Where, server: Pick<McpServer, 'id' | 'name'>): Promise<McpSignInStarted> => {
    opener.current = document.activeElement;
    const started = await sendCommand<McpSignInStarted>({ type: 'mcp.login', ...where, id: server.id });
    if (started.asksForCode && started.url) setSigning({ where, id: server.id, name: server.name, url: started.url });
    return started;
  };

  const dialog = signing && (
    <CodeDialog
      signing={signing}
      onClose={() => setSigning(null)}
      onSignedIn={(listed) => {
        setSigning(null);
        onSignedIn(listed, signing.name);
      }}
      // The button that opened it was disabled in between and lost the focus.
      onClosed={() => opener.current instanceof HTMLElement && opener.current.focus()}
    />
  );
  return { start, dialog };
}

function CodeDialog({
  signing: { where, id, name, url },
  onClose,
  onSignedIn,
  onClosed,
}: {
  signing: Signing;
  onClose: () => void;
  onSignedIn: (listed: McpServerList) => void;
  onClosed: () => void;
}) {
  const [verifying, setVerifying] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);

  const cancel = () => {
    void sendCommand({ type: 'mcp.login.cancel', ...where, id }).catch(() => {});
    onClose();
  };
  const submit = async (code: string) => {
    setVerifying(true);
    setRefused(null);
    try {
      const listed = await sendCommand<McpServerList>({ type: 'mcp.login.code', ...where, id, code });
      if (open.current) onSignedIn(listed);
    } catch (e: unknown) {
      if (!open.current) return;
      setRefused(e instanceof Error ? e.message : String(e));
      setVerifying(false);
    }
  };

  return (
    <Dialog open onOpenChange={(next) => !next && cancel()}>
      <DialogContent
        data-testid="mcp-signin-dialog"
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          onClosed();
        }}
      >
        <DialogHeader>
          <DialogTitle>Sign in to {name}</DialogTitle>
          <DialogDescription className="sr-only">Sign in on the page, then enter the code it gives you.</DialogDescription>
        </DialogHeader>
        <SignInPage url={url} />
        <SignInCodeField verifying={verifying} refused={refused} onSubmit={(code) => void submit(code)} />
        <DialogFooter>
          <Button variant="outline" onClick={cancel} data-testid="mcp-signin-cancel">
            Cancel
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
