'use client';

/**
 * The composer's attachment button. On a touch screen it opens a menu of where
 * the attachment comes from. On a computer, which has only files, it opens the
 * file picker.
 */
import type { RefObject } from 'react';

import { Camera, File, Image as ImageIcon, Paperclip } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Tooltip } from '@/components/ui/tooltip';
import { useTouchScreen } from '@/hooks/use-touch-screen';

const LABEL = 'Attach an image or a file';

type Input = RefObject<HTMLInputElement>;

export function AttachButton({ camera, gallery, files }: { camera: Input; gallery: Input; files: Input }) {
  const touch = useTouchScreen();
  const button = (
    <Button
      variant="ghost"
      mode="icon"
      size="sm"
      radius="full"
      className="text-muted-foreground"
      aria-label={LABEL}
      data-testid="attach-image"
      onClick={touch ? undefined : () => files.current?.click()}
    >
      <Paperclip className="h-4 w-4" />
    </Button>
  );
  if (!touch) return <Tooltip label={LABEL}>{button}</Tooltip>;

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>{button}</DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="start" className="min-w-44">
        <DropdownMenuItem onSelect={() => camera.current?.click()}>
          <Camera aria-hidden="true" /> Camera
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => gallery.current?.click()}>
          <ImageIcon aria-hidden="true" /> Gallery
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => files.current?.click()}>
          <File aria-hidden="true" /> Files
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
