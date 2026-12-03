/**
 * The chip: every pill of text in the app, whatever it names.
 *
 * Its colours are the `--color-*` names spelled once in `src/app/globals.css`
 * against whichever theme is live; a hue the data carries comes in as `hue`
 * (docs/designs/app-shell.md §1.5). Nothing here writes a finished colour.
 *
 * Its HEIGHT is spelled once too, and by `size` below — including on a phone.
 * It is a minimum, the same for every chip of that size: one line of words is
 * exactly that tall, and a chip grows only when its words take a second line.
 * A clickable chip is drawn as whatever it has to be to be clicked, which is
 * `<Badge asChild><Button>` for a card and `<Badge asChild><a href>` for a file
 * or a site, and the coarse-pointer floor in `globals.css` names exactly those
 * elements. So the same chip came out at 19px where it was a `span` and 44px
 * where it was a button or a link, which is the complaint the user made off
 * the running app — "badges are far too tall on mobile" (bw-e3dw.16). The chip
 * is excluded from that floor by its own `data-slot` and given an invisible
 * 44px-tall target instead; the reasoning, and why the target grows only up and
 * down, is written where the floor is. Nothing here has to know about it, which
 * is the point: a chip is a word, and `size` is the only thing that says how
 * tall a word is.
 */
import * as React from 'react';

import { cva, type VariantProps } from 'class-variance-authority';
import { Slot as SlotPrimitive } from 'radix-ui';

import { cn } from '@/lib/utils';

export interface BadgeProps extends React.HTMLAttributes<HTMLDivElement>, VariantProps<typeof badgeVariants> {
  asChild?: boolean;
  dotClassName?: string;
  disabled?: boolean;
}

export interface BadgeButtonProps
  extends React.ButtonHTMLAttributes<HTMLDivElement>,
    VariantProps<typeof badgeButtonVariants> {
  asChild?: boolean;
}

export type BadgeDotProps = React.ComponentPropsWithoutRef<typeof BadgeDot>;

const badgeVariants = cva(
    // Clicked, a chip brightens its OWN border and nothing else. It used to throw
  // a two-pixel ring an offset away from itself, which on a line of chips drew a
  // halo over the chips either side of it and read as an error box — the manager
  // saw one and asked for the outline gone (bw-4wcd.6). The border is already
  // there and already transparent, so lighting it moves nothing.
  //
  // On `focus`, not `focus-visible`: the browser's visible-focus rule is defined
  // to stay OFF for a pointer click on a button — hiding the ring for the mouse
  // is the whole reason it exists — so a chip hung on it brightened for the
  // keyboard alone and did nothing at all for the click they described
  // (bw-4wcd.12). The ring stays suppressed either way, so the keyboard reader
  // loses nothing: the same brightened border is what marks it.
  //
  // `align-middle` is for the one place a chip is not a row's child: written
  // into a sentence. A chip is an inline-flex box whose first item is its icon,
  // and a browser reads such a box's baseline off that first item — an icon has
  // none, so its BOTTOM edge is used, which hung every chip named in a message a
  // third of a line above the words around it (bw-8fh2.1). Centring it on the
  // text's own middle does not depend on the icon at all. Everywhere else a chip
  // sits inside a flex row, where vertical-align is not read.
  //
  // A chip centres its LINE box, and a line box is not what the eye reads. A
  // font's ascent and descent are not symmetric about its letters, so centring
  // the line box lands the letters off the middle of the pill while the icon
  // beside them lands dead centre.
  //
  // What the eye reads in a chip is its lowercase letters, the band from the
  // top of an x to the baseline: nearly every label is lowercase, and centring
  // the capitals, or the whole of the letters from the top of a d to the
  // bottom of a g, left them reading low or high (bw-uzf6.1, bw-81xy8.1). So
  // the label's box is trimmed to exactly that band with `text-box`, taken
  // from the font itself, and the pill centres it with no number written down
  // (bw-ytwt9.1). It goes on the label because trim does not apply through
  // the chip's own flex box (CSS Inline Layout 3 §6.2).
  //
  // Trimmed, the box is shorter than the letters, and a label wrapped in
  // `truncate` hides what overflows it, which would cut off the tops of d and
  // l and the tails of g and y (bw-96is.20, bw-jaoz.1). The equal padding
  // gives both their room back without moving the centre. `[data-slot]`
  // spares the dot and the button, which are not text.
  //
  // The padding is only there to undo the trim, so it is given only where the
  // trim happens. Firefox, and Zen on top of it, has no `text-box`: it drew
  // the label untrimmed with the padding still added, and every chip whose
  // height comes from its words stood 27px beside its 20px neighbours
  // (bw-3nv0s.1).
  //
  // Its height is `size`'s minimum and nothing else. `!h-auto` is there so
  // no caller and no element a chip is drawn as can give it another: a chip
  // drawn as a `size="sm"` button was 32px tall the moment a chip's height
  // became a minimum, because the button's own `h-8` was a second answer
  // (bw-3nv0s.1).
  //
  // Every chip is drawn in the body face, and so is everything inside it. A
  // chip that switched to monospace sat higher than the ones beside it, because
  // each face puts its letters at a different height in the same box, and
  // correcting that face by face is a fight nobody wins (bw-81xy8.1). Marked
  // important so a caller's `font-mono`, or a label's own, cannot bring it back.
  //
  // Inside a chip, a quoted word is drawn by the chip and not by the page. A
  // chip in a message is built from what the user wrote, and if the label was
  // written in backticks — `board-actor.py` — the markdown leaves a `<code>`
  // inside the chip, which the typography preset then gives a grey fill, its
  // own padding and its own corners (`prose-code:*` in markdown-body.tsx). That
  // block is taller than the room inside the pill, so it was painted straight
  // over the chip's border along the top and bottom, leaving the two rounded
  // ends showing and nothing between them: the manager reported chips with "a
  // border around the corners but not the centre" (bw-s5op.3).
  //
  // Marked important because the preset's dark-mode rule carries two classes
  // and would otherwise outrank a plain descendant rule — and with the `!` in
  // FRONT, because this project builds with Tailwind 3.4, where a trailing `!`
  // is not the important marker but part of the class name, so the rule is
  // never emitted and nothing warns. `[font:inherit]` rather than a list of
  // resets: it returns family, size, weight and line height to the chip's in
  // one declaration, which is what `size` below spent two comments getting
  // right.
  '![font-family:var(--font-body)] [&_*]:![font-family:inherit] !h-auto inline-flex items-center whitespace-nowrap justify-center align-middle border border-transparent font-medium focus:outline-hidden focus-visible:outline-hidden focus:border-current [&_svg]:-ms-px [&_svg]:shrink-0 [&>span:not([data-slot])]:[text-box:trim-both_ex_alphabetic] supports-[text-box:trim-both_ex_alphabetic]:[&>span:not([data-slot])]:py-[0.35em] [&_code]:!bg-transparent [&_code]:!p-0 [&_code]:!rounded-none [&_code]:!text-inherit [&_code]:![font:inherit]',
  {
    variants: {
      variant: {
        primary: 'bg-primary text-primary-foreground',
        secondary: 'bg-secondary text-secondary-foreground',
        success:
          'bg-[var(--color-success-accent)] text-[var(--color-success-foreground,var(--color-white))]',
        warning:
          'bg-[var(--color-warning-accent)] text-[var(--color-warning-foreground,var(--color-white))]',
        info: 'bg-[var(--color-info-accent)] text-[var(--color-info-foreground,var(--color-white))]',
        outline: 'bg-transparent border border-border text-secondary-foreground',
        destructive: 'bg-destructive text-destructive-foreground',
        // A card that holds other cards has its own colour in every theme.
        epic: 'bg-[var(--color-epic-accent)] text-[var(--color-epic-foreground)]',
      },
      appearance: {
        default: '',
        light: '',
        outline: '',
        ghost: 'border-transparent bg-transparent',
      },
      disabled: {
        true: 'opacity-50 pointer-events-none',
      },
      size: {
        lg: 'rounded-md px-[0.5rem] min-h-7 min-w-7 gap-1.5 text-xs [&_svg]:size-3.5',
        md: 'rounded-md px-[0.45rem] min-h-6 min-w-6 gap-1.5 text-xs [&_svg]:size-3.5 ',
        // Same fault as `xs` below, one size up, and it arrived the moment the
        // rail's chips were moved onto this size: 0.75rem of line for 0.6875rem
        // of letters cuts the tail off every g and y inside a `truncate`
        // (bw-jaoz.1). The letters get room to be whole; the badge's own 1.25rem
        // is untouched, so nothing beside it moves.
        sm: 'rounded-sm px-[0.325rem] min-h-5 min-w-5 gap-1 text-[0.6875rem] leading-[0.9375rem] [&_svg]:size-3',
        // The line the text is drawn on used to be shorter than the text
        // itself — 0.5rem of room for 0.625rem of letters — and a label inside
        // a badge is usually wrapped in `truncate`, which hides whatever will
        // not fit. So every letter that hangs below the line lost its tail:
        // the rail's chip read "Workina" where it says "Working" (bw-96is.20).
        // Still well inside the badge's own 1rem height, so nothing beside it
        // moves; only the box the letters are allowed to use grows.
        xs: 'rounded-sm px-[0.25rem] min-h-4 min-w-4 gap-1 text-[0.625rem] leading-[0.875rem] [&_svg]:size-3',
      },
      shape: {
        default: '',
        circle: 'rounded-full',
      },
      // A chip whose words are an address — a file's path — which can be most
      // of a line by itself. It is let break anywhere, rather than running out
      // of the message it sits in. It says nothing about height: every chip's
      // height is `size`'s minimum, which the words exceed only when they
      // really take a second line. It used to swap the size's fixed height for
      // one of its own, so a file chip was sized by a different rule from every
      // other chip, and any change inside the label moved one kind and not the
      // other (bw-3nv0s.1). A chip that names a card, a chat or a skill never
      // wraps; it ends in an ellipsis instead (`reference-badge.tsx`).
      wrap: {
        true: 'max-w-full whitespace-normal break-all',
      },
    },
    compoundVariants: [
      /* Light */
      {
        variant: 'primary',
        appearance: 'light',
        className:
          'text-[var(--color-primary-accent)] bg-[var(--color-primary-soft)]',
      },
      {
        variant: 'secondary',
        appearance: 'light',
        className: 'bg-secondary text-secondary-foreground',
      },
      {
        variant: 'success',
        appearance: 'light',
        className:
          'text-[var(--color-success-accent)] bg-[var(--color-success-soft)]',
      },
      {
        variant: 'warning',
        appearance: 'light',
        className:
          'text-[var(--color-warning-accent)] bg-[var(--color-warning-soft)]',
      },
      {
        variant: 'info',
        appearance: 'light',
        className:
          'text-[var(--color-info-accent)] bg-[var(--color-info-soft)]',
      },
      {
        variant: 'epic',
        appearance: 'light',
        className: 'text-[var(--color-epic-accent)] bg-[var(--color-epic-soft)]',
      },
      {
        variant: 'epic',
        appearance: 'outline',
        className:
          'text-[var(--color-epic-accent)] border-[var(--color-epic-soft)] bg-[var(--color-epic-soft)]',
      },
      {
        variant: 'epic',
        appearance: 'ghost',
        className: 'text-[var(--color-epic-accent)]',
      },
      {
        variant: 'destructive',
        appearance: 'light',
        className:
          'text-[var(--color-destructive-accent)] bg-[var(--color-destructive-soft)]',
      },
      /* Outline */
      {
        variant: 'primary',
        appearance: 'outline',
        className:
          'text-[var(--color-primary-accent)] border-[var(--color-primary-soft)] bg-[var(--color-primary-soft)]',
      },
      {
        variant: 'success',
        appearance: 'outline',
        className:
          'text-[var(--color-success-accent)] border-[var(--color-success-soft)] bg-[var(--color-success-soft)]',
      },
      {
        variant: 'warning',
        appearance: 'outline',
        className:
          'text-[var(--color-warning-accent)] border-[var(--color-warning-soft)] bg-[var(--color-warning-soft)]',
      },
      {
        variant: 'info',
        appearance: 'outline',
        className:
          'text-[var(--color-info-accent)] border-[var(--color-info-soft)] bg-[var(--color-info-soft)]',
      },
      {
        variant: 'destructive',
        appearance: 'outline',
        className:
          'text-[var(--color-destructive-accent)] border-[var(--color-destructive-soft)] bg-[var(--color-destructive-soft)]',
      },
      /* Ghost */
      {
        variant: 'primary',
        appearance: 'ghost',
        className: 'text-primary',
      },
      {
        variant: 'secondary',
        appearance: 'ghost',
        className: 'text-secondary-foreground',
      },
      {
        variant: 'success',
        appearance: 'ghost',
        className: 'text-[var(--color-success-accent)]',
      },
      {
        variant: 'warning',
        appearance: 'ghost',
        className: 'text-[var(--color-warning-accent)]',
      },
      {
        variant: 'info',
        appearance: 'ghost',
        className: 'text-[var(--color-info-accent)]',
      },
      {
        variant: 'destructive',
        appearance: 'ghost',
        className: 'text-destructive',
      },

      { size: 'lg', appearance: 'ghost', className: 'px-0' },
      { size: 'md', appearance: 'ghost', className: 'px-0' },
      { size: 'sm', appearance: 'ghost', className: 'px-0' },
      { size: 'xs', appearance: 'ghost', className: 'px-0' },
    ],
    defaultVariants: {
      variant: 'primary',
      appearance: 'default',
      size: 'md',
    },
  },
);

const badgeButtonVariants = cva(
  'cursor-pointer transition-all inline-flex items-center justify-center leading-none size-3.5 [&>svg]:opacity-100! [&>svg]:size-3.5! p-0 rounded-md -me-0.5 opacity-60 hover:opacity-100',
  {
    variants: {
      variant: {
        default: '',
      },
    },
    defaultVariants: {
      variant: 'default',
    },
  },
);

type BadgeOwnProps = React.ComponentProps<'span'> &
  VariantProps<typeof badgeVariants> & {
    asChild?: boolean;
    /**
     * A hue in degrees the DATA carries — a tag hashed to its own colour. It
     * overrides `variant`, and the rest of the chip is mixed against the live
     * theme in `globals.css` (docs/designs/app-shell.md §1.5).
     */
    hue?: number;
    /**
     * A colour the DATA carries as a hex string — a tag's own `#rrggbb`. The
     * chip is washed in it, lettered and edged in it; `colorFill` says how
     * hard. It overrides `variant`, and it is the one place in the app a tag's
     * hex becomes a style, so the screens that show tags write none of theirs
     * own.
     */
    color?: string;
    /**
     * `tint` is how a tag reads resting; `faint` is paler still, for a choice
     * not taken; `solid` fills the chip with the colour, for a choice taken.
     */
    colorFill?: 'tint' | 'faint' | 'solid';
  };

/*
 * The look of a chip drawn in a colour the data carries. The two-digit
 * suffixes on a hex are alpha: `20` is an eighth of the colour, `10` a
 * sixteenth, `50` a third. Any other colour — a theme's `var(--…)` handed out
 * by a chart — is thinned by the same amounts with `color-mix`.
 */
const HEX = /^#[0-9a-f]{6}$/i;
const thinned = (color: string, hexAlpha: string, percent: number) =>
  HEX.test(color) ? `${color}${hexAlpha}` : `color-mix(in srgb, ${color} ${percent}%, transparent)`;

function colorStyle(color: string, fill: 'tint' | 'faint' | 'solid'): React.CSSProperties {
  if (fill === 'solid') return { backgroundColor: color, color: '#fff', borderColor: color };
  if (fill === 'faint') return { backgroundColor: thinned(color, '10', 6), color, borderColor: thinned(color, '50', 31) };
  return { backgroundColor: thinned(color, '20', 12.5), color, borderColor: color };
}

/**
 * Forwards its ref, and that is load-bearing rather than tidy.
 *
 * A chip is what the app hangs its pop-ups on — `<PopoverTrigger asChild><Badge
 * asChild><button>` — and the thing that positions a pop-up learns where to put
 * it by measuring the element the trigger's ref points at. React 18 drops a ref
 * handed to a plain function, so that measurement never happened: the `+N` on a
 * chat's line opened its list of the remaining cards a whole viewport above the
 * screen, at the placeholder spot a popper sits at before it is placed, and the
 * manager clicking it saw nothing happen at all (bw-4wcd.5, measured on the
 * running copy 2026-08-19).
 */
const Badge = React.forwardRef<HTMLSpanElement, BadgeOwnProps>(function Badge(
  { className, variant, size, appearance, shape, wrap, asChild = false, disabled, hue, color, colorFill = 'tint', style, ...props },
  ref,
) {
  const Comp = asChild ? SlotPrimitive.Slot : 'span';
  const hued = hue !== undefined;
  const colored = !hued && !!color;

  return (
    <Comp
      ref={ref}
      data-slot="badge"
      className={cn(
        badgeVariants({ variant: hued || colored ? 'outline' : variant, size, appearance, shape, wrap, disabled }),
        hued && (appearance === 'light' ? 'badge-hue' : 'badge-hue badge-hue-strong'),
        className,
      )}
      style={
        hued
          ? ({ ...style, '--tag-h': String(hue) } as React.CSSProperties)
          : colored
            ? { ...colorStyle(color, colorFill), ...style }
            : style
      }
      {...props}
    />
  );
});

/**
 * The small press inside a chip — the cross that takes a branch off a list.
 * A real button, so the keyboard reaches it and Enter presses it; it was a
 * `span` wearing `role="button"`, which a screen reader announced and a Tab
 * key walked straight past.
 */
function BadgeButton({
  className,
  variant,
  asChild = false,
  ...props
}: React.ComponentProps<'button'> & VariantProps<typeof badgeButtonVariants> & { asChild?: boolean }) {
  const Comp = asChild ? SlotPrimitive.Slot : 'button';
  return (
    <Comp
      data-slot="badge-button"
      className={cn(badgeButtonVariants({ variant, className }))}
      {...(asChild ? {} : { type: 'button' as const })}
      {...props}
    />
  );
}

/*
 * A dot is drawn in the colour of the words around it, so a screen colours it
 * the way it colours text. Inside a chip it is quieter than the chip's words;
 * standing on its own as a state's mark — a tool that is running, a file with
 * unsaved work — it is `solid`, the state's full colour.
 */
const badgeDotVariants = cva('shrink-0 rounded-full bg-current', {
  variants: {
    size: {
      xs: 'size-1.5',
      sm: 'size-2',
      md: 'size-3',
    },
    solid: {
      true: '',
      false: 'opacity-75',
    },
  },
  defaultVariants: { size: 'xs', solid: false },
});

type BadgeDotOwnProps = Omit<React.ComponentProps<'span'>, 'color' | 'ref'> &
  VariantProps<typeof badgeDotVariants> & {
    /** A colour the DATA carries as a hex string — a tag's own `#rrggbb`. */
    color?: string;
  };

/** Forwards its ref for the same reason the chip does: a tooltip hangs on it. */
const BadgeDot = React.forwardRef<HTMLSpanElement, BadgeDotOwnProps>(function BadgeDot(
  { className, size, solid, color, style, ...props },
  ref,
) {
  return (
    <span
      ref={ref}
      data-slot="badge-dot"
      className={cn(badgeDotVariants({ size, solid }), className)}
      style={color ? { color, ...style } : style}
      {...props}
    />
  );
});

/**
 * The same chip, built as a DOM node rather than rendered.
 *
 * CodeMirror draws the message input's contents itself: a badge standing in for
 * an attachment or a path is a `WidgetType`, whose `toDOM` hands back an
 * element, so there is no React there to render `<Badge>` into. That one seam
 * is how the composer's image chip came to be a SECOND chip — it borrowed
 * `badgeVariants` but not the component, and so shipped without the icon, the
 * file kind's colour, and, worst, without the `data-slot` below. The floor in
 * `globals.css` exempts chips from the 44px touch minimum BY that attribute,
 * so the chip stood 20px under a mouse and 44px under a thumb, which is the
 * complaint the user made off the running app (bw-e9p5.1).
 *
 * So the seam is closed here instead of being re-spelled there: this is the
 * component, in the one shape the message input can accept. `one-set-of-parts`
 * cannot catch a chip built this way — it reads JSX class strings, and these
 * are assignments — so the only thing keeping the two honest is that there is
 * nowhere else to get a chip from.
 */
export function badgeElement(
  tag: 'span' | 'button',
  options: VariantProps<typeof badgeVariants> & { className?: string } = {},
): HTMLElement {
  const { className, ...variants } = options;
  const el = document.createElement(tag);
  if (tag === 'button') (el as HTMLButtonElement).type = 'button';
  el.setAttribute('data-slot', 'badge');
  el.className = cn(badgeVariants(variants), className);
  return el;
}

export { Badge, BadgeButton, BadgeDot, badgeDotVariants, badgeVariants };
