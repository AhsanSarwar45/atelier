import { useMemo } from 'react';

// eslint-disable-next-line no-restricted-imports -- the one place that has Next's own
import { useRouter as useNextRouter } from 'next/navigation';

import { confirmMove } from '@/lib/unsaved';

/** Next's router. `push` asks first when text typed on a settings page would be lost. */
export function useRouter(): ReturnType<typeof useNextRouter> {
  const router = useNextRouter();
  return useMemo(() => ({ ...router, push: (...to) => confirmMove(to[0], () => router.push(...to)) }), [router]);
}
