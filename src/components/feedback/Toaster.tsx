import { Toaster as SonnerToaster } from "sonner";
import { useSettings } from "@/lib/query/settings";

/**
 * Toasts (design system › 菜单 · 对话框 · Toast): a white card at the bottom
 * centre, gone in two seconds, state shown by the icon's colour only —
 * success green, failure red, warning amber, info grey. The close button
 * sits on the top-right corner.
 */
export function Toaster() {
  const { data: settings } = useSettings();
  // Sonner takes "light" | "dark" | "system"; the app's theme is a
  // three-valued enum of its own.
  const theme = settings?.general.theme;
  const sonnerTheme =
    theme === undefined || theme === "System"
      ? "system"
      : theme === "Dark"
        ? "dark"
        : "light";

  return (
    <SonnerToaster
      position="bottom-center"
      theme={sonnerTheme}
      toastOptions={{
        duration: 2000,
        // unstyled: Sonner's own selectors are more specific than Tailwind
        // classes and would win over the background and the close button's
        // position, so the whole toast is drawn here. Position, stacking and
        // the slide in / out stay Sonner's job — do not give a toast a
        // `position` class, it is stacked with absolute + transform.
        unstyled: true,
        classNames: {
          toast:
            "group flex w-full items-center gap-2.5 rounded-panel border border-border bg-surface py-2.5 pe-3.5 ps-3 text-body text-fg-1 shadow-v7-lg",
          content: "flex min-w-0 flex-1 flex-col gap-0.5 selectable",
          title: "text-body font-medium",
          description: "text-caption text-fg-2",
          icon: "flex h-4 w-4 shrink-0 items-center justify-center [&>svg]:h-4 [&>svg]:w-4",
          success: "[&_[data-icon]]:text-success",
          error: "[&_[data-icon]]:text-danger",
          warning: "[&_[data-icon]]:text-warning",
          info: "[&_[data-icon]]:text-fg-2",
          loading: "[&_[data-icon]]:text-fg-2",
          closeButton:
            "absolute -end-2 -top-2 flex h-5 w-5 items-center justify-center rounded-full border border-border bg-surface text-fg-2 shadow-v7-sm transition-colors hover:text-fg-1 [&>svg]:h-3 [&>svg]:w-3",
          actionButton:
            "h-6 shrink-0 rounded-control px-2 text-caption font-medium text-action-text transition-colors hover:bg-subtle",
          cancelButton:
            "h-6 shrink-0 rounded-control px-2 text-caption text-fg-2 transition-colors hover:bg-subtle",
        },
      }}
    />
  );
}
