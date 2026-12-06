import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { RouterProvider } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { router } from "./router";

vi.mock("@/lib/query/profiles", () => ({
  useProfiles: () => ({ data: [], isLoading: false, isError: false, error: null }),
  useCreateProfile: () => ({ mutate: () => {}, isPending: false }),
  useUpdateProfile: () => ({ mutate: () => {}, isPending: false }),
  useDeleteProfile: () => ({ mutate: () => {} }),
  useDuplicateProfile: () => ({ mutate: () => {} }),
}));
vi.mock("@/lib/query/tunnels", () => ({
  useStartTunnel: () => ({ mutate: () => {} }),
  useStopTunnel: () => ({ mutate: () => {} }),
  useTunnels: () => ({ data: [] }),
}));
vi.mock("@/lib/query/settings", () => ({
  useSettings: () => ({ data: null }),
}));
vi.mock("@/lib/query/ssh-config", () => ({
  useSshHosts: () => ({ data: [], isLoading: false, error: null }),
}));

function wrap(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <I18nextProvider i18n={i18n}>{node}</I18nextProvider>
    </QueryClientProvider>
  );
}

describe("router", () => {
  it("redirects / to /profiles and renders the profile list", async () => {
    render(wrap(<RouterProvider router={router} />));
    expect(await screen.findByText("Janus SSH")).toBeInTheDocument();
    expect(screen.getByText("Profiles")).toBeInTheDocument();
  });
});
