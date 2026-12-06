import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils/cn";

/**
 * A chip (design system › 徽章): 20px high, fully rounded, 11px / 500. A soft
 * background with the matching text colour — never a solid colour block. At
 * most two on one card.
 */
const chipVariants = cva(
  "inline-flex h-5 shrink-0 items-center gap-1 whitespace-nowrap rounded-full px-2 text-badge",
  {
    variants: {
      tone: {
        outline: "border border-border-strong text-fg-2",
        neutral: "bg-subtle text-fg-2",
        action: "bg-action-soft text-action-text",
        success: "bg-success-soft text-success-text",
        warning: "bg-warning-soft text-warning-text",
        danger: "bg-danger-soft text-danger-text",
      },
    },
    defaultVariants: {
      tone: "neutral",
    },
  },
);

export interface ChipProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof chipVariants> {
  /** A 6px dot in the chip's colour, for a state ("Running", "312ms"). */
  dot?: boolean;
}

export function Chip({ className, tone, dot, children, ...props }: ChipProps) {
  return (
    <span className={cn(chipVariants({ tone }), className)} {...props}>
      {dot ? (
        <span
          aria-hidden="true"
          className="h-1.5 w-1.5 rounded-full bg-current"
        />
      ) : null}
      {children}
    </span>
  );
}
