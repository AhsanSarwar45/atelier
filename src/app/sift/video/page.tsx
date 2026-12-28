'use client';

import { whenEnabled } from '@/sift/guard';

const VideoPage = whenEnabled(() => import('@/sift/video-page').then((m) => m.VideoPage));
export default VideoPage;
