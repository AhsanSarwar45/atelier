'use client';

import { useEffect, useState } from 'react';

import { SettingRow, SettingsGroup } from '@/components/settings/section';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';
import {
  readNewChatDefaults,
  saveNewChatAutoApprove,
  saveNewChatProvider,
  type NewChatDefaults,
} from '@/workbench/new-chat-defaults';
import type { Provider } from '@/workbench/protocol';
import { providerName } from '@/workbench/provider-icon';

const NONE = 'none';

/**
 * What a new chat starts with: the agent it opens on and whether auto-approve
 * is on. The same values the new chat's own pickers keep.
 */
export function NewChatSettings() {
  const [defaults, setDefaults] = useState<NewChatDefaults | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    readNewChatDefaults()
      .then((read) => live && setDefaults(read))
      .catch((e: unknown) => live && setProblem(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, []);

  const save = (run: () => Promise<NewChatDefaults>) => {
    setProblem(null);
    run().then(setDefaults, (e: unknown) => setProblem(e instanceof Error ? e.message : String(e)));
  };

  return (
    <SettingsGroup title="New chats" data-testid="new-chat-settings">
      <SettingRow label="Agent" description="The agent a new chat opens on">
        <Select
          value={defaults?.provider ?? NONE}
          disabled={!defaults}
          onValueChange={(value) => save(() => saveNewChatProvider(value === NONE ? null : (value as Provider)))}
        >
          <SelectTrigger className="w-44" aria-label="Agent for new chats" data-testid="new-chat-provider">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NONE}>Not chosen</SelectItem>
            <SelectItem value="claude">{providerName('claude')}</SelectItem>
            <SelectItem value="codex">{providerName('codex')}</SelectItem>
          </SelectContent>
        </Select>
      </SettingRow>
      <SettingRow label="Auto-approve" description="New chats approve each tool request for you">
        <Switch
          aria-label="Auto-approve new chats"
          checked={defaults?.autoApprove === true}
          disabled={!defaults}
          onCheckedChange={(on) => save(() => saveNewChatAutoApprove(on))}
          data-testid="new-chat-auto-approve"
        />
      </SettingRow>
      {problem && (
        <p role="alert" className="px-3 pb-3 text-sm text-danger">
          {problem}
        </p>
      )}
    </SettingsGroup>
  );
}
