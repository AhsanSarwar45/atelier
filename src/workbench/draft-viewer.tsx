'use client';

/**
 * A file of the message that is being written, opened full size. An image can
 * be drawn on here, and taken out of the message.
 */
import { useState } from 'react';

import { PenLine, Trash2 } from 'lucide-react';

import { AttachmentViewer } from '@/workbench/attachment-viewer';
import type { DraftFile } from '@/workbench/draft-files';
import { ImageMarkup } from '@/workbench/image-markup';
import { ViewerAction } from '@/workbench/image-viewer';
import type { ImagePayload } from '@/workbench/protocol';

export function DraftViewer({ files, first, onReplace, onRemove, onClose }: {
  /** Every file of the message that can be opened, in the order they are written. */
  files: readonly DraftFile[];
  /** The one that was clicked. */
  first: ImagePayload;
  /** Puts another image in a file's place in the message. */
  onReplace: (old: DraftFile, image: ImagePayload) => void;
  onRemove: (file: DraftFile) => void;
  onClose: () => void;
}) {
  const [marking, setMarking] = useState<DraftFile | null>(null);
  const named = (shown: ImagePayload) => files.find(({ file }) => file === shown);

  return (
    <>
      <AttachmentViewer
        image={first}
        set={files.map(({ file }) => file)}
        onClose={onClose}
        actions={(shown) => (
          <>
            <ViewerAction icon={PenLine} label="Markup" testId="image-viewer-markup" onClick={() => setMarking(named(shown) ?? null)} />
            <ViewerAction icon={Trash2} label="Remove" testId="image-viewer-remove"
              onClick={() => {
                const file = named(shown);
                onClose();
                if (file) onRemove(file);
              }} />
          </>
        )}
      />
      {marking && (
        <ImageMarkup image={marking.file} onSave={(image) => onReplace(marking, image)} onClose={() => setMarking(null)} />
      )}
    </>
  );
}
