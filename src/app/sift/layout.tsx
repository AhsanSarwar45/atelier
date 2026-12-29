import type { ReactNode } from 'react';

import { SiftWindow } from '@/sift/window';

/** The lists and an open video are drawn here, because a video plays on while its page changes. */
export default function SiftLayout({ children }: { children: ReactNode }) {
  return (
    <>
      <SiftWindow />
      {children}
    </>
  );
}
