import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const { tMock } = vi.hoisted(() => ({ tMock: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (k: string, vars?: Record<string, unknown>) => {
      tMock(k, vars);
      return vars ? `${k}:${JSON.stringify(vars)}` : k;
    },
  }),
}));

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import {
  useProjects,
  useCreateProject,
  useDeleteProject,
  useAssignProfiles,
  useReorderProjects,
  useStartProject,
  useStopProject,
} from "./projects";
import { toast } from "sonner";

function makeWrapper() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: React.ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

const project = {
  id: "22222222-2222-4222-8222-222222222222",
  name: "payments",
  color: "blue",
  description: null,
  order: 0,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

describe("useProjects", () => {
  it("loads projects via invoke", async () => {
    invokeMock.mockResolvedValueOnce([project]);
    const { result } = renderHook(() => useProjects(), { wrapper: makeWrapper() });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([project]);
    expect(invokeMock).toHaveBeenCalledWith("list_projects");
  });
});

describe("useCreateProject", () => {
  it("calls create_project with camelCase-free arguments", async () => {
    invokeMock.mockResolvedValueOnce(project);
    const { result } = renderHook(() => useCreateProject(), { wrapper: makeWrapper() });
    result.current.mutate({ name: "payments", color: "blue", description: null });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("create_project", {
      name: "payments",
      color: "blue",
      description: null,
    });
  });
});

describe("useDeleteProject", () => {
  it("calls delete_project with id", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useDeleteProject(), { wrapper: makeWrapper() });
    result.current.mutate(project.id);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("delete_project", { id: project.id });
  });
});

describe("useReorderProjects", () => {
  it("calls reorder_projects with orderedIds", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useReorderProjects(), { wrapper: makeWrapper() });
    result.current.mutate([project.id]);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("reorder_projects", { orderedIds: [project.id] });
  });
});

describe("useAssignProfiles", () => {
  it("calls assign_profiles with projectId and profileIds", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useAssignProfiles(), { wrapper: makeWrapper() });
    result.current.mutate({ projectId: project.id, profileIds: ["p1", "p2"] });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("assign_profiles", {
      projectId: project.id,
      profileIds: ["p1", "p2"],
    });
  });

  it("passes a null projectId when removing from a project", async () => {
    invokeMock.mockResolvedValueOnce(null);
    const { result } = renderHook(() => useAssignProfiles(), { wrapper: makeWrapper() });
    result.current.mutate({ projectId: null, profileIds: ["p1"] });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("assign_profiles", {
      projectId: null,
      profileIds: ["p1"],
    });
  });
});

describe("useStartProject", () => {
  it("calls start_project with projectId and parses the report", async () => {
    invokeMock.mockResolvedValueOnce({ changed: ["a"], skipped: [], failed: [] });
    const { result } = renderHook(() => useStartProject(), { wrapper: makeWrapper() });
    result.current.mutate(project.id);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(invokeMock).toHaveBeenCalledWith("start_project", { projectId: project.id });
    expect(result.current.data).toEqual({ changed: ["a"], skipped: [], failed: [] });
  });
});

/** The failed-profile list must go through the i18n keys — the mock `t`
 *  renders `key:{"…":…}`, so the toast text spells out which keys were used. */
describe("the failure toast", () => {
  const failure = { name: "payments", error: "ssh exited 255" };
  const expectedItem = `projects.failureItem:${JSON.stringify({
    name: failure.name,
    error: failure.error,
  })}`;
  const expectedToast = `projects.runFailed:${JSON.stringify({
    count: 1,
    names: expectedItem,
  })}`;

  beforeEach(() => {
    tMock.mockClear();
    vi.mocked(toast.error).mockClear();
  });

  it("routes the failed names through the i18n keys on start", async () => {
    invokeMock.mockResolvedValueOnce({ changed: [], skipped: [], failed: [failure] });
    const { result } = renderHook(() => useStartProject(), { wrapper: makeWrapper() });
    result.current.mutate(project.id);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(toast.error).toHaveBeenCalledWith(expectedToast);
    expect(tMock).toHaveBeenCalledWith("projects.failureItem", {
      name: failure.name,
      error: failure.error,
    });
    expect(tMock.mock.calls.some((c) => c[0] === "projects.listSeparator")).toBe(true);
    // No hard-coded CJK punctuation in the English UI.
    expect(vi.mocked(toast.error).mock.calls[0][0]).not.toMatch(/[（）、]/);
  });

  it("routes the failed names through the i18n keys on stop", async () => {
    invokeMock.mockResolvedValueOnce({ changed: [], skipped: [], failed: [failure] });
    const { result } = renderHook(() => useStopProject(), { wrapper: makeWrapper() });
    result.current.mutate(project.id);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(toast.error).toHaveBeenCalledWith(expectedToast);
    expect(tMock).toHaveBeenCalledWith("projects.failureItem", {
      name: failure.name,
      error: failure.error,
    });
    expect(tMock.mock.calls.some((c) => c[0] === "projects.listSeparator")).toBe(true);
    expect(vi.mocked(toast.error).mock.calls[0][0]).not.toMatch(/[（）、]/);
  });
});
