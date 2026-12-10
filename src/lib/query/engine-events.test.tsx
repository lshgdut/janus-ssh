import { describe, expect, it, vi, beforeEach } from "vitest";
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

// Every test starts with a fresh mock: the call list is what the tests
// read, and a call left behind by the previous test would make an
// assertion pass for the wrong reason.
//
// **The braces matter.** `mockReset()` returns the mock, and a hook that
// returns a function is registered as a teardown — so
// `beforeEach(() => listenMock.mockReset())` would call the mock once
// more after the last test. A mock that rejects (the "no Tauri here"
// case) would then fail the test with an unhandled rejection, and a mock
// that never resolves would hang the teardown until it times out.
beforeEach(() => {
  listenMock.mockReset();
});

describe("useEngineEvents", () => {
  it("invalidates profile, tunnel, project and settings queries on a state change", async () => {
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
    // The project list has to come too: a `project add` in a terminal
    // leaves the open window's grouping stale without it.
    expect(keys).toContainEqual({ queryKey: ["projects"] });
    expect(keys).toContainEqual({ queryKey: ["settings"] });
  });

  it("stops listening when the component unmounts", async () => {
    const unlisten = vi.fn();
    listenMock.mockResolvedValue(unlisten);
    const qc = new QueryClient();

    const { unmount } = renderHook(() => useEngineEvents(), { wrapper: makeWrapper(qc) });
    await waitFor(() => expect(listenMock).toHaveBeenCalledTimes(1));

    unmount();

    await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(1));
  });

  it("takes the listener down again when the component unmounts before it is registered", async () => {
    // The listener is registered asynchronously — the component can be
    // gone by the time the promise resolves. The listener must not be
    // left behind: it would keep the query client alive and fire into a
    // component that is no longer on the screen.
    const unlisten = vi.fn();
    let resolveListen: (fn: () => void) => void = () => {};
    listenMock.mockImplementation(
      () =>
        new Promise<() => void>((resolve) => {
          resolveListen = resolve;
        }),
    );
    const qc = new QueryClient();

    const { unmount } = renderHook(() => useEngineEvents(), { wrapper: makeWrapper(qc) });
    await waitFor(() => expect(listenMock).toHaveBeenCalledTimes(1));

    // The component goes away while the registration is still pending.
    unmount();
    expect(unlisten).not.toHaveBeenCalled();

    // Now the registration arrives — the hook has to take it down again.
    resolveListen(unlisten);

    await waitFor(() => expect(unlisten).toHaveBeenCalledTimes(1));
  });

  it("does nothing when the event API is unavailable", async () => {
    // Not running inside Tauri (tests, SSR) — `listen` rejects. That must
    // not take the app down.
    listenMock.mockRejectedValue(new Error("no tauri here"));
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");

    renderHook(() => useEngineEvents(), { wrapper: makeWrapper(qc) });

    await waitFor(() => expect(listenMock).toHaveBeenCalledTimes(1));
    expect(invalidate).not.toHaveBeenCalled();
  });
});
