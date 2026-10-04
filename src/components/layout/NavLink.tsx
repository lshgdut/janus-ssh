import { NavLink as RouterNavLink } from "react-router-dom";
import { cn } from "@/lib/utils/cn";
import type { ReactNode } from "react";

interface Props {
  to: string;
  icon: ReactNode;
  children: ReactNode;
}

export function NavLink({ to, icon, children }: Props) {
  return (
    <RouterNavLink
      to={to}
      className={({ isActive }) =>
        cn(
          "w-full flex items-center gap-2 px-3 py-2 text-sm rounded",
          isActive
            ? "bg-accent text-accent-foreground"
            : "hover:bg-accent/50"
        )
      }
    >
      {icon}
      <span>{children}</span>
    </RouterNavLink>
  );
}
