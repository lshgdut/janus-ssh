import { useEffect, useMemo, useRef, useState } from "react";
import { fieldClass } from "@/components/ui/input";
import { cn } from "@/lib/utils/cn";

interface ComboboxProps {
  id?: string;
  value: string;
  onChange: (value: string) => void;
  options: string[];
  placeholder?: string;
  /** Shown when the filter matches nothing. */
  emptyLabel?: string;
  className?: string;
}

/**
 * A text field with a list of suggestions.
 *
 * **Not a `<datalist>`.** The browser draws the datalist's popup itself —
 * in a webview that is the OS's own dropdown, which cannot be styled: no
 * hover state, no selected state, and it looks like a control from
 * another decade. This one is a plain listbox, so every state is ours.
 *
 * The value is free text: an option that is not in the list is legal
 * (a host alias that is not in `~/.ssh/config` yet).
 */
export function Combobox({
  id,
  value,
  onChange,
  options,
  placeholder,
  emptyLabel,
  className,
}: ComboboxProps) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const listId = id ? `${id}-listbox` : undefined;

  const filtered = useMemo(() => {
    const query = value.trim().toLowerCase();
    if (!query) return options;
    return options.filter((option) => option.toLowerCase().includes(query));
  }, [options, value]);

  // A click outside closes the list. The option's own handler runs on
  // mousedown and calls `preventDefault`, so the input keeps its focus and
  // this never races with the selection.
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: MouseEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, [open]);

  const pick = (option: string) => {
    onChange(option);
    setOpen(false);
    setActive(0);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setOpen(true);
      setActive((current) => Math.min(current + 1, Math.max(filtered.length - 1, 0)));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActive((current) => Math.max(current - 1, 0));
    } else if (event.key === "Enter") {
      if (open && filtered[active]) {
        event.preventDefault();
        pick(filtered[active]);
      }
    } else if (event.key === "Escape") {
      setOpen(false);
    }
  };

  return (
    <div ref={root} className="relative">
      <input
        id={id}
        type="text"
        role="combobox"
        aria-expanded={open}
        aria-controls={listId}
        aria-autocomplete="list"
        autoComplete="off"
        placeholder={placeholder}
        value={value}
        onChange={(event) => {
          onChange(event.target.value);
          setOpen(true);
          setActive(0);
        }}
        onFocus={() => setOpen(true)}
        onKeyDown={onKeyDown}
        className={cn(fieldClass, "h-control", className)}
      />

      {open && (
        <ul
          id={listId}
          role="listbox"
          data-testid={id ? `${id}-listbox` : undefined}
          className="absolute z-20 mt-1 max-h-56 w-full overflow-y-auto rounded-panel border border-border bg-surface p-1 shadow-v7-md"
        >
          {filtered.length === 0 && (
            <li className="px-2 py-1.5 text-body text-fg-3">
              {emptyLabel ?? "—"}
            </li>
          )}
          {filtered.map((option, index) => (
            <li
              key={option}
              role="option"
              aria-selected={index === active}
              onMouseEnter={() => setActive(index)}
              // mousedown, not click: the input would lose its focus (and
              // the list with it) before the click landed.
              onMouseDown={(event) => {
                event.preventDefault();
                pick(option);
              }}
              className={cn(
                "flex h-[30px] cursor-pointer items-center rounded-control px-2 text-body",
                index === active
                  ? "bg-subtle text-fg-1"
                  : "text-fg-1 hover:bg-subtle"
              )}
            >
              {option}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
