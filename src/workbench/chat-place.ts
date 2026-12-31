/**
 * Where a chat runs, for a control in its transcript that is about that place:
 * a connector is turned on for the account and the project of the chat it is
 * shown in. Null outside a chat.
 */
import { createContext } from 'react';

import type { ConnectorAccount } from '@/workbench/connectors';

export interface ChatPlace extends ConnectorAccount {
  projectId: string | null;
}

export const ChatPlaceContext = createContext<ChatPlace | null>(null);
