'use client';

/** The header over an open file: its path, and what can be done with it. */
import type { ReactNode } from 'react';

import { ExternalLink, FolderOpen } from 'lucide-react';

import { ToolButton } from '@/components/shell';
import { DownloadFileTool } from '@/workbench/download-file';
import { openLocalPath } from '@/workbench/open-local-path';
import { useServerComputer } from '@/workbench/server-computer';

function Breadcrumb({ relative }: { relative: string }) {
  const parts = relative.split('/').filter(Boolean);
  const name = parts.length > 0 ? parts[parts.length - 1] : relative;
  const folders = parts.slice(0, -1);
  return (
    <span data-testid="file-viewer-breadcrumb" className="flex min-w-0 items-baseline truncate font-mono text-xs">
      {folders.length > 0 && (
        // The folders give way first, so the file name stays readable on a phone.
        <span className="min-w-0 shrink-[9999] truncate text-t-faint">
          {folders.map((folder, at) => (
            <span key={`${folder}-${at}`}>
              {folder}
              <span className="pl-1 pr-2 text-t-faint/60">/</span>
            </span>
          ))}
        </span>
      )}
      <span className="min-w-0 truncate font-medium text-t-primary">{name}</span>
    </span>
  );
}

export function FileHeader({ relative, children }: { relative: string; children: ReactNode }) {
  return (
    <div
      data-testid="file-viewer-header"
      className="flex shrink-0 items-center gap-2 border-b border-b-default bg-surface-raised/50 px-3 py-1.5"
    >
      <Breadcrumb relative={relative} />
      {children}
    </div>
  );
}

/** Download, and the programs of the server's computer for a browser on it. */
export function FileActions({ path, line }: { path: string; line?: number | null }) {
  const serverComputer = useServerComputer();
  return (
    <>
      <DownloadFileTool path={path} testId="file-viewer-download" />
      {serverComputer && (
        <>
          <ToolButton
            size="2xs"
            icon={<ExternalLink />}
            label="Open in editor"
            data-testid="file-viewer-open-editor"
            onClick={() => openLocalPath(path, 'vscode', line)}
          />
          <ToolButton
            size="2xs"
            icon={<FolderOpen />}
            label="Reveal in file manager"
            data-testid="file-viewer-reveal"
            onClick={() => openLocalPath(path, 'finder')}
          />
        </>
      )}
    </>
  );
}
