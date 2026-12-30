"use client"

import { useRef, type ReactNode } from "react"

import * as AlertDialogPrimitive from "@radix-ui/react-alert-dialog"

import { Button } from "@/components/ui/button"
import { dialogDescriptionStyles, DialogFooter, dialogOverlayStyles, dialogTitleStyles, dialogVariants } from "@/components/ui/dialog"
import { Spinner } from "@/components/ui/spinner"
import { cn } from "@/lib/utils"

interface ConfirmDialogProps {
  /** Leave `open` and `onOpenChange` out when a `trigger` opens the question. */
  open?: boolean
  /** Runs with false on Cancel and on Escape, but not while `busy`. */
  onOpenChange?: (open: boolean) => void
  /** The button that opens the question. */
  trigger?: ReactNode
  /** The question. */
  title: ReactNode
  /** What the action does, and whether it can be undone. */
  description: ReactNode
  /** More to read or choose before answering: a list, a picker. */
  children?: ReactNode
  /** Why the action failed. */
  error?: ReactNode
  /** The words on the button that does it: a verb, never "OK". */
  action: ReactNode
  onConfirm: () => void
  /** The words on the button that does not. */
  cancel?: ReactNode
  /** `destructive` when something is lost, `primary` otherwise. */
  tone?: "destructive" | "primary"
  /** The action is running. Neither button answers, and the question cannot be closed. */
  busy?: boolean
  /** The action cannot be done yet: nothing is chosen. */
  disabled?: boolean
  /**
   * The question stays open after the action's button, until `open` says
   * otherwise: for an action that takes a moment and whose failure is shown here.
   */
  keepOpen?: boolean
  /** `wide` for a question with a list in it. */
  width?: "normal" | "wide"
  /** Which button has the focus at first. The harmless one, unless the action is. */
  focus?: "cancel" | "action"
  /** Test ids for the box and its two buttons. */
  testIds?: { dialog?: string; cancel?: string; action?: string }
}

/**
 * The question before something that is hard to take back.
 *
 * Every confirmation in the app is one of these. A screen gives the words and
 * what happens; the width, the spacing, the order of the buttons and how they
 * stack on a phone are set here alone, so no screen can get them wrong. That is
 * also why the pieces are not exported.
 */
export function ConfirmDialog({
  open,
  onOpenChange,
  trigger,
  title,
  description,
  children,
  error,
  action,
  onConfirm,
  cancel = "Cancel",
  tone = "destructive",
  busy = false,
  disabled = false,
  keepOpen = false,
  width = "normal",
  focus = "cancel",
  testIds = {},
}: ConfirmDialogProps) {
  const act = useRef<HTMLButtonElement>(null)
  // A closing question still fades out after its owner has forgotten what it was about.
  const words = useRef({ title, description, children, action })
  if (open !== false) words.current = { title, description, children, action }
  const shown = words.current

  const confirm = (
    <Button ref={act} variant={tone} disabled={busy || disabled} data-testid={testIds.action} onClick={onConfirm}
      className="h-auto whitespace-normal py-2">
      {busy && <Spinner size="inherit" />}
      {shown.action}
    </Button>
  )

  return (
    <AlertDialogPrimitive.Root open={open} onOpenChange={(now) => { if (now || !busy) onOpenChange?.(now) }}>
      {trigger && <AlertDialogPrimitive.Trigger asChild>{trigger}</AlertDialogPrimitive.Trigger>}
      <AlertDialogPrimitive.Portal>
        <AlertDialogPrimitive.Overlay data-slot="confirm-dialog-overlay" className={dialogOverlayStyles} />
        <AlertDialogPrimitive.Content
          data-slot="confirm-dialog"
          data-testid={testIds.dialog}
          className={cn(
            dialogVariants({ shape: "box" }),
            "w-[calc(100%-2rem)] rounded-lg break-words",
            width === "wide" ? "max-w-xl" : "max-w-md",
          )}
          onOpenAutoFocus={focus === "action" ? (event) => { event.preventDefault(); act.current?.focus() } : undefined}
        >
          <div className="space-y-2">
            <AlertDialogPrimitive.Title className={cn(dialogTitleStyles, "leading-snug")}>{shown.title}</AlertDialogPrimitive.Title>
            <AlertDialogPrimitive.Description asChild className={dialogDescriptionStyles}>
              <div>{shown.description}</div>
            </AlertDialogPrimitive.Description>
          </div>
          {shown.children}
          {error && <div role="alert" className="text-sm text-danger">{error}</div>}
          <DialogFooter>
            <AlertDialogPrimitive.Cancel asChild>
              <Button variant="outline" disabled={busy} data-testid={testIds.cancel} className="h-auto whitespace-normal py-2">{cancel}</Button>
            </AlertDialogPrimitive.Cancel>
            {keepOpen ? confirm : <AlertDialogPrimitive.Action asChild>{confirm}</AlertDialogPrimitive.Action>}
          </DialogFooter>
        </AlertDialogPrimitive.Content>
      </AlertDialogPrimitive.Portal>
    </AlertDialogPrimitive.Root>
  )
}
