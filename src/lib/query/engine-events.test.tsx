import { describe, expect, it, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";

const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({
  listen: listenMock,
}));

import { useEngineEvents } from "./engine-events";

function makeWrapper(qc: QueryClient) {
  return ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

describe("useEngineEvents", () => {
  it("invalidates profile, tunnel and settings queries on a state change", async () => {
    listenMock.mockResolvedValue(() => {});
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");

    renderHook(() => useEngineEvents(), { wrapper: makeWrapper(qc) });

    expect(listenMock).toHaveBeenCalledWith("janus:state-changed", expect.any(Function));

    // Grab the handler that was registered and fire it.
    const handler = listenMock.mock.calls[0][1] as (e: unknown) => void;
    handler({ payload: "update_profile" });
    await Promise.resolve();

    const keys = invalidate.mock.calls.map((c) => c[0]);
    expect(keys).toContainEqual({ queryKey: ["profiles"] });
    expect(keys).toContainEqual({ queryKey: ["tunnels"] });
    expect(keys).toContainEqual({ queryKey: ["settings"] });
  });

  it("stops listening when the component unmounts", async () => {
    const unlisten = vi.fn();
    listenMock.mockResolvedValue(unlisten);
    const qc = new QueryClient();

    const { unmount } = renderHook(() => useEngineEvents(), { wrapper: makeWrapper(qc) });
    await waitFor(() => expect(listenMock).toHaveBeenCalled());

    unmount();

    await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(1));
  });

  it("does nothing when the event API is unavailable", async () => {
    // Not running inside Tauri (tests, SSR) — `listen` rejects. That must
    // not take the app down.
    listenMock.mockRejectedValue(new Error("no tauri here"));
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");

    renderHook(() => useEngineEvents(), { wrapper: makeWrapper(qc) });

    await waitFor(() => expect(listenMock).toHaveBeenCalled());
    expect(invalidate).not.toHaveBeenCalled();
  });
});
