'use client';

import { whenEnabled } from '@/sift/guard';

const SiftPage = whenEnabled(() => import('@/sift/home').then((m) => m.Home));

export default SiftPage;
