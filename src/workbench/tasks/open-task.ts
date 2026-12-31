import { addressWith } from '@/lib/address';
import { pushAddress } from '@/lib/unsaved';

/**
 * Opens a task's detail in the Tasks tab from a card or row in a chat. A new
 * history entry, so Back returns to the chat (the checklist does the same).
 */
export function openTaskDetail(number: number): void {
  pushAddress(addressWith(new URLSearchParams(window.location.search), { tab: 'tasks', task: number, message: null }));
}
