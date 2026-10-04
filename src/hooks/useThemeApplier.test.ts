import { describe, it, expect, beforeEach } from "vitest";
import { renderHook } from "@testing-library/react";
import { useThemeApplier } from "./useThemeApplier";

beforeEach(() => {
  document.documentElement.classList.remove("dark");
});

describe("useThemeApplier", () => {
  it("toggles dark class when theme is 'Dark'", () => {
    renderHook(() => useThemeApplier("Dark"));
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("removes dark class when theme is 'Light'", () => {
    document.documentElement.classList.add("dark");
    renderHook(() => useThemeApplier("Light"));
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });

  it("uses prefers-color-scheme when theme is 'System' (dark)", () => {
    Object.defineProperty(window, "matchMedia", {
      value: (q: string) => ({
        matches: q.includes("dark"),
        addEventListener: () => {},
        removeEventListener: () => {},
      }),
      writable: true,
    });
    renderHook(() => useThemeApplier("System"));
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });
});
