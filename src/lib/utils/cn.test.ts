import { describe, it, expect } from "vitest";
import { cn } from "./cn";

describe("cn", () => {
  it("merges tailwind classes (later wins)", () => {
    expect(cn("px-2", "px-4")).toBe("px-4");
  });
  it("drops falsy values", () => {
    expect(cn("a", false, null, undefined, "b")).toBe("a b");
  });
  it("accepts object form from clsx", () => {
    expect(cn({ "text-red-500": true, hidden: false })).toBe("text-red-500");
  });
  it("knows the v7 type roles are sizes, not colours", () => {
    // Without the tailwind-merge extension `text-body` reads as a colour and
    // would drop `text-fg-1` (or be dropped by it).
    expect(cn("text-body", "text-fg-1")).toBe("text-body text-fg-1");
    expect(cn("text-fg-1", "text-fg-2")).toBe("text-fg-2");
  });
});
