import { useEffect } from "react";
import type { Theme } from "@/lib/schemas";

export function useThemeApplier(theme: Theme) {
  useEffect(() => {
    const root = document.documentElement;
    const effective = theme === "System"
      ? (window.matchMedia("(prefers-color-scheme: dark)").matches ? "Dark" : "Light")
      : theme;
    root.classList.toggle("dark", effective === "Dark");
  }, [theme]);
}
