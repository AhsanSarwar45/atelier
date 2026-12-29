/** Sift's two pages. */
export const LISTS = '/sift';
export const VIDEO = '/sift/video';

/** Changes the address of the open video in place. */
export type ChangeAddress = (change: (address: URLSearchParams) => void) => void;
