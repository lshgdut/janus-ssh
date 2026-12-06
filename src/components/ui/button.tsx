import * as React from "react";
import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils/cn";

/**
 * Buttons (design system › 按钮). **One solid button per view**; everything
 * else is `neutral` (outlined, for actions on a card) or `quiet`
 * (transparent, for secondary actions in a header). White on the theme
 * colour is low contrast, so the solid variant is 600 weight.
 *
 * Pressing an action button scales it to .96; a trigger that opens a menu or
 * popover (`aria-haspopup`) does not — the overlay has its own enter
 * animation and two at once reads as a stutter.
 */
const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-control text-body font-medium transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50",
  {
    variants: {
      variant: {
        // Theme colour: the single primary action of a view.
        solid:
          "border border-transparent bg-action font-semibold text-action-fg hover:bg-action-hover",
        // Outlined: "Switch", "Add", "Duplicate"… on a card or in a footer.
        neutral:
          "border border-border-strong bg-surface text-fg-1 hover:bg-subtle disabled:opacity-100 disabled:border-border disabled:bg-transparent disabled:text-fg-3",
        // Transparent: secondary actions in a header.
        quiet: "border border-transparent text-fg-1 hover:bg-subtle",
        destructive:
          "border border-transparent bg-danger text-white hover:brightness-110",
        link: "text-action-text underline-offset-4 hover:underline",
      },
      size: {
        // compact (28) inside cards and dialogs, regular (32) in headers.
        compact:
          "h-control-sm px-3 transition-[background-color,filter,scale] active:scale-[0.96] [&[aria-haspopup]]:active:scale-100",
        regular:
          "h-control px-3.5 transition-[background-color,filter,scale] active:scale-[0.96] [&[aria-haspopup]]:active:scale-100",
        "icon-compact":
          "h-control-sm w-control-sm rounded-control p-0 text-fg-2 transition-[background-color,color,scale] hover:text-fg-1 active:scale-[0.96] [&[aria-haspopup]]:active:scale-100",
      },
    },
    defaultVariants: {
      variant: "solid",
      size: "regular",
    },
  },
);

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean;
}

const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild = false, ...props }, ref) => {
    const Comp = asChild ? Slot : "button";
    return (
      <Comp
        className={cn(buttonVariants({ variant, size, className }))}
        ref={ref}
        {...props}
      />
    );
  },
);
Button.displayName = "Button";

export { Button, buttonVariants };
