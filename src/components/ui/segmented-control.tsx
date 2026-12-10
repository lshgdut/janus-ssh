import { cn } from "@/lib/utils/cn";

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

interface Props<T extends string> {
  value: T;
  options: SegmentedOption<T>[];
  onChange: (value: T) => void;
  ariaLabel?: string;
  className?: string;
}

/**
 * A two-or-more-way switch — "By project | All".
 *
 * Plain buttons with `aria-pressed`, not a Radix tabs primitive: there is no
 * panel to associate with, and a tablist would promise a tabpanel that does
 * not exist.
 */
export function SegmentedControl<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
  className,
}: Props<T>) {
  return (
    <div
      role="group"
      aria-label={ariaLabel}
      className={cn(
        "inline-flex h-control items-center gap-0.5 rounded-control border border-border bg-app p-0.5",
        className,
      )}
    >
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          aria-pressed={option.value === value}
          onClick={() => onChange(option.value)}
          className={cn(
            "h-full rounded-[5px] px-2.5 text-body transition-colors",
            option.value === value
              ? "bg-surface text-fg-1 shadow-v7-sm"
              : "text-fg-3 hover:text-fg-1",
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
