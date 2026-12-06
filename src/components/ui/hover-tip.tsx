import * as React from "react";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { isKeyboardModality } from "@/lib/inputModality";

export interface HoverTipProps {
  /** What the button does, in one short sentence. Empty renders the child as is. */
  content?: React.ReactNode;
  /** A focusable element (a button) that can take a ref. */
  children: React.ReactElement;
  side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  /** Close when the pointer leaves the trigger; the tip takes no pointer events. */
  disableHoverableContent?: boolean;
}

/** A trailing "…" is the convention for "opens a dialog"; in a tip it reads
 *  as truncation, so it is dropped. */
function stripEllipsis(content: React.ReactNode): React.ReactNode {
  return typeof content === "string"
    ? content.replace(/\s*(…|\.{3})$/, "")
    : content;
}

/** Radix skips opening on focus when the event is defaultPrevented. */
function keepClosedUnlessKeyboard(event: React.FocusEvent) {
  if (!isKeyboardModality()) event.preventDefault();
}

/**
 * The hover tip: a dark pill that appears the moment the pointer is over the
 * trigger. It carries its own zero-delay provider, so it works anywhere.
 * Every icon-only button reports what it does through this; the button still
 * needs its own `aria-label`.
 *
 * Only keyboard focus opens it. When a menu or popover closes, Radix hands
 * focus back to the trigger — that must not count as a hover, or the tip
 * pops up and stays (the pointer was never on it).
 */
export function HoverTip({
  content,
  children,
  side = "bottom",
  align = "center",
  disableHoverableContent,
}: HoverTipProps) {
  if (content === undefined || content === null || content === "") {
    return children;
  }
  return (
    <TooltipProvider delayDuration={0} skipDelayDuration={0}>
      <Tooltip disableHoverableContent={disableHoverableContent}>
        <TooltipTrigger asChild onFocus={keepClosedUnlessKeyboard}>
          {children}
        </TooltipTrigger>
        <TooltipContent
          side={side}
          align={align}
          className={
            disableHoverableContent ? "pointer-events-none" : undefined
          }
        >
          {stripEllipsis(content)}
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}
