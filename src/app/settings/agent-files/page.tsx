/**
 * The old address of the agent files. They are the Files tab of Agent guidance
 * now; a link already pasted somewhere still opens them.
 */
'use client';

import { useEffect } from 'react';


import { settingsHref } from '@/components/settings/settings-map';
import { useRouter } from '@/hooks/use-router';

export default function AgentFilesPage() {
  const router = useRouter();
  useEffect(() => {
    router.replace(settingsHref('app', { page: 'library', tab: 'files' }));
  }, [router]);
  return null;
}
