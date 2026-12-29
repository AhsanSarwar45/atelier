/**
 * The old address of the agent files. They are the Files tab of Agent guidance
 * now; a link already pasted somewhere still opens them.
 */
'use client';

import { useEffect } from 'react';

import { useRouter } from 'next/navigation';

import { settingsHref } from '@/components/settings/settings-map';

export default function AgentFilesPage() {
  const router = useRouter();
  useEffect(() => {
    router.replace(settingsHref('app', { page: 'library', tab: 'files' }));
  }, [router]);
  return null;
}
