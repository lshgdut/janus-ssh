import { Outlet } from "react-router-dom";
import { useSettings } from "@/lib/query/settings";
import { useThemeApplier } from "@/hooks/useThemeApplier";
import { Sidebar } from "./Sidebar";
import { Toaster } from "@/components/feedback/Toaster";

export function AppShell() {
  const { data: settings } = useSettings();
  useThemeApplier(settings?.general.theme ?? "System");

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
