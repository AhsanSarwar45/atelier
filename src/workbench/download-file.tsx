'use client';

import { Download } from 'lucide-react';

import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { toast } from '@/hooks/use-toast';
import { fs, request } from '@/lib/api';
import { tellAndroidApp } from '@/workbench/android-app';

/** Hands the browser something the page holds, to keep as a download. */
export function saveBlob(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  document.body.appendChild(link);
  link.click();
  link.remove();
  // Keep the blob alive until the browser has accepted the download.
  window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** Read the original bytes, including binary files and text beyond the preview limit. */
async function downloadFile(path: string): Promise<void> {
  const url = `/api/fs/media?path=${encodeURIComponent(path)}`;
  const name = path.split(/[\\/]/).pop() || 'download';
  // Android's web view cannot save what the page holds; the app downloads it.
  if (tellAndroidApp({ type: 'download', url, name })) return;
  try {
    const response = await request(url, { deadlineMs: 5 * 60_000 });
    // The range-based media endpoint returns 416 for an empty file. Confirm
    // its size through the user before treating that refusal as empty bytes.
    const empty = response.status === 416 && (await fs.read(path)).size === 0;
    if (!response.ok && !empty) throw new Error(await response.text());
    saveBlob(empty ? new Blob([]) : await response.blob(), name);
  } catch (error) {
    toast({
      title: "Couldn't download file. Try again.",
      description: error instanceof Error ? error.message : undefined,
      variant: 'destructive',
    });
  }
}

export function DownloadFileItem({ path, disabled, testId }: {
  path: string;
  disabled?: boolean;
  testId: string;
}) {
  return (
    <DropdownMenuItem data-testid={testId} disabled={disabled} onSelect={() => void downloadFile(path)}>
      <Download aria-hidden="true" /> Download
    </DropdownMenuItem>
  );
}
