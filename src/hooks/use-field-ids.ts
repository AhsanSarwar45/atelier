import { useCallback, useId } from 'react';

/**
 * Names the controls of one form for their labels. The ids are its own: a chat
 * shows the same settings page more than once, and a label with the id of
 * another page's control would move the focus there.
 */
export function useFieldIds(): (name: string) => string {
  const own = useId();
  return useCallback((name: string) => `${own}-${name}`, [own]);
}
