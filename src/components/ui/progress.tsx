"use client"

import * as React from "react"

import * as ProgressPrimitive from "@radix-ui/react-progress"
import { cva, type VariantProps } from "class-variance-authority"

import { cn } from "@/lib/utils"

/**
 * What colour the filled part is. A bar that measures a usage limit — a plan's
 * usage windows, a task's tokens — turns as it nears its limit, and those
 * screens each kept their own table of which colour meant which trouble. The
 * colours are the theme's own feedback colours, so they follow the theme.
 */
const progressIndicatorVariants = cva("h-full w-full flex-1 transition-all", {
  variants: {
    /**
     * `steady` is for a bar fed a new reading every second or so: it glides
     * from one reading to the next over that second rather than jumping, so
     * a slow job reads as moving instead of as a row of steps.
     */
    pace: {
      quick: "",
      steady: "duration-1000 ease-linear",
    },
    tone: {
      default: "bg-primary",
      success: "bg-success",
      warning: "bg-warning",
      danger: "bg-destructive",
    },
  },
  defaultVariants: {
    pace: "quick",
    tone: "default",
  },
})

/**
 * How thick the bar is. `md` is a bar that stands on its own; the thinner ones
 * sit under a line of words that already say what they measure.
 */
const progressVariants = cva("relative w-full overflow-hidden rounded-full bg-primary/20", {
  variants: {
    size: {
      xs: "h-1",
      sm: "h-1.5",
      md: "h-2",
    },
  },
  defaultVariants: {
    size: "md",
  },
})

const Progress = React.forwardRef<
  React.ElementRef<typeof ProgressPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof ProgressPrimitive.Root> &
    VariantProps<typeof progressIndicatorVariants> &
    VariantProps<typeof progressVariants> & {
      /**
       * Work is happening but nothing says how much is left. A short segment
       * sweeps the track instead of an empty bar, which reads as stalled: a
       * Homebrew refresh ran for fifty seconds behind a bar that never moved
       * (bw-45wvy).
       */
      indeterminate?: boolean
    }
>(({ className, value, max, tone, pace, size, indeterminate, ...props }, ref) => (
  <ProgressPrimitive.Root
    ref={ref}
    // Handed to the primitive as well as drawn, so the bar says how full it is
    // out loud. Without it every bar in the app reported itself as
    // indeterminate however far along it was, because the value was pulled out
    // of the props here and only ever used for the inline transform below.
    // `null` is how the primitive spells "no idea yet", which is the honest
    // answer for a download whose size nothing declared.
    value={indeterminate ? null : (value ?? null)}
    max={max}
    className={cn(progressVariants({ size }), className)}
    {...props}
  >
    {indeterminate ? (
      <ProgressPrimitive.Indicator
        data-tone={tone ?? "default"}
        data-indeterminate=""
        className={cn(progressIndicatorVariants({ tone }), "progress-sweep absolute inset-y-0 w-1/3")}
      />
    ) : (
      <ProgressPrimitive.Indicator
        data-tone={tone ?? "default"}
        className={progressIndicatorVariants({ tone, pace })}
        // A share of `max`, not of 100: three of six steps is half full. Drawn
        // by width, so the fill never sits outside the track.
        style={{ width: `${Math.min(100, Math.max(0, ((value || 0) / (max || 100)) * 100))}%` }}
      />
    )}
  </ProgressPrimitive.Root>
))
Progress.displayName = ProgressPrimitive.Root.displayName

export { Progress, progressIndicatorVariants, progressVariants }
