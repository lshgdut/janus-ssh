import * as React from "react";
import { cn } from "@/lib/utils/cn";

/**
 * The shared look of inputs and textareas (design system › 输入): radius 6,
 * `border-strong` outline, and on focus the outline plus a 3px glow take the
 * theme colour. An invalid field gets a red outline. Do not hand-assemble
 * this from a native control's classes — use `Input` / `Textarea`.
 */
export const fieldClass =
  "w-full rounded-control border border-border-strong bg-surface px-2.5 text-body text-fg-1 transition-[border-color,box-shadow] placeholder:text-fg-3 focus:border-ring focus:outline-none focus:ring-[3px] focus:ring-ring/20 dark:focus:ring-ring/15 focus-visible:outline-none aria-[invalid=true]:border-danger disabled:cursor-not-allowed disabled:opacity-50";

export type InputProps = React.InputHTMLAttributes<HTMLInputElement>;

const Input = React.forwardRef<HTMLInputElement, InputProps>(
  ({ className, type, ...props }, ref) => {
    return (
      <input
        type={type}
        className={cn(fieldClass, "flex h-control py-1", className)}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        ref={ref}
        {...props}
      />
    );
  },
);
Input.displayName = "Input";

export { Input };
