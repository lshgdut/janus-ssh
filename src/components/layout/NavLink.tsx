import { NavLink as RouterNavLink } from "react-router-dom";
import { cn } from "@/lib/utils/cn";
import type { ReactNode } from "react";

interface Props {
  to: string;
  icon?: ReactNode;
  children: ReactNode;
}

/** A sidebar row: 28px high, radius 6, `--bg-selected` when it is the
 *  current route. */
export function NavLink({ to, icon, children }: Props) {
  return (
    <RouterNavLink
      to={to}
      className={({ isActive }) =>
        cn(
          "flex h-nav-row w-full items-center gap-2 rounded-control px-2 text-body transition-colors",
          isActive
            ? "bg-selected font-medium text-fg-1"
            : "text-fg-2 hover:bg-subtle hover:text-fg-1"
        )
      }
    >
      {icon}
      {children}
    </RouterNavLink>
  );
}
