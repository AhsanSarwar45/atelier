import type { ReactNode } from 'react';

import type { FreshChatSettings } from '@/workbench/fresh-chat-settings';
import type { WbpCommand } from '@/workbench/protocol';
import type { ProviderInfo } from '@/workbench/providers';

/** A message of the user, sent now or queued behind the reply that is being written. */
export type ChatMessage = Extract<WbpCommand, { type: 'prompt.send' | 'prompt.queue' }>;

/**
 * A page that shows a chat in a panel of its own, next to something else. The
 * chat then has no list of chats, no details and no tools in the app's bar.
 */
export interface ChatHost {
  /** The chat is created by its first message. Until then nothing of it exists. */
  fresh: boolean;
  /** Sends a message, and creates the chat with these settings first when it is `fresh`. */
  send: (message: ChatMessage, settings?: FreshChatSettings) => Promise<unknown>;
  /** The permission mode its chats start in, when that is not the provider's default. */
  startMode?: (provider: ProviderInfo) => string | undefined;
  /** Shown in place of a conversation while there is none. */
  empty?: ReactNode;
  /** What the page plays: a position in it that a reply names becomes a button. */
  times?: { until: number; go: (seconds: number) => void };
}
