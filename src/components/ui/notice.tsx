import * as React from "react";
import { AlertTriangle, CircleAlert, Info, X, type LucideIcon } from "lucide-react";
import { cn } from "@/lib/utils/cn";

/**
 * A notice bar (design system › 通知条 · 说明卡): radius 10, a 16px icon on
 * the left, a soft background — **no coloured left border**. One line centres
 * icon, text and buttons vertically; a second line aligns the icon with the
 * first.
 */
export type NoticeTone = "neutral" | "warning" | "danger";

const TONE: Record<
  NoticeTone,
  { box: string; icon: string; Icon: LucideIcon }
> = {
  neutral: { box: "bg-subtle", icon: "text-fg-2", Icon: Info },
  warning: {
    box: "bg-warning-soft",
    icon: "text-warning-text",
    Icon: AlertTriangle,
  },
  danger: {
    box: "bg-danger-soft",
    icon: "text-danger-text",
    Icon: CircleAlert,
  },
};

export interface NoticeProps {
  tone?: NoticeTone;
  icon?: LucideIcon;
  /** The first line, 13px. */
  title: React.ReactNode;
  /** The second line, 12px in --text-2. */
  children?: React.ReactNode;
  /** Buttons on the right (use `Button size="compact"`). */
  actions?: React.ReactNode;
  /** Pass to make it dismissible, together with the close button's name. */
  onDismiss?: () => void;
  dismissLabel?: string;
  /** An error that appears after an action is announced: `role="alert"`. */
  role?: React.AriaRole;
  className?: string;
}

export function Notice({
  tone = "neutral",
  icon,
  title,
  children,
  actions,
  onDismiss,
  dismissLabel,
  role,
  className,
}: NoticeProps) {
  const style = TONE[tone];
  const Icon = icon ?? style.Icon;
  return (
    <div
      role={role}
      className={cn(
        "flex gap-2.5 rounded-panel py-2.5 pe-3.5 ps-[19px] text-body text-fg-1",
        children ? "items-start" : "items-center",
        style.box,
        className,
      )}
    >
      <Icon
        aria-hidden="true"
        strokeWidth={1.5}
        className={cn("h-4 w-4 shrink-0", children && "mt-0.5", style.icon)}
      />
      <div className="min-w-0 flex-1">
        <div>{title}</div>
        {children ? (
          <div className="mt-0.5 text-caption text-fg-2">{children}</div>
        ) : null}
      </div>
      {actions ? (
        <div className="flex shrink-0 items-center gap-2 self-center">
          {actions}
        </div>
      ) : null}
      {onDismiss ? (
        <button
          type="button"
          aria-label={dismissLabel}
          onClick={onDismiss}
          className="-me-1 inline-flex h-6 w-6 shrink-0 items-center justify-center self-center rounded-control text-fg-2 transition-colors hover:bg-black/5 hover:text-fg-1 dark:hover:bg-white/10"
        >
          <X className="h-4 w-4" strokeWidth={1.5} />
        </button>
      ) : null}
    </div>
  );
}
