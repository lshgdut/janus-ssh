import { Outlet } from "react-router-dom";
import { useSettings } from "@/lib/query/settings";
import { useEngineEvents } from "@/lib/query/engine-events";
import { useThemeApplier } from "@/hooks/useThemeApplier";
import { Sidebar } from "./Sidebar";
import { Toaster } from "@/components/feedback/Toaster";

export function AppShell() {
  const { data: settings } = useSettings();
  useThemeApplier(settings?.general.theme ?? "System");
  // The CLI drives the same engine over local IPC — refresh the window
  // when it changes something behind our back.
  useEngineEvents();

  return (
    <div className="flex h-screen bg-background text-foreground">
      <Sidebar />
      <main className="flex-1 overflow-auto">
        <Outlet />
      </main>
      <Toaster />
    </div>
  );
}
