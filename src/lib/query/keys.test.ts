import { describe, it, expect } from "vitest";
import { qk } from "./keys";

describe("qk (query keys factory)", () => {
  it("profiles.all is stable", () => {
    expect(qk.profiles.all).toEqual(["profiles"]);
  });
  it("profiles.detail depends on id", () => {
    expect(qk.profiles.detail("abc")).toEqual(["profiles", "abc"]);
  });
  it("tunnels.all", () => {
    expect(qk.tunnels.all).toEqual(["tunnels"]);
  });
  it("projects.all", () => {
    expect(qk.projects.all).toEqual(["projects"]);
  });
  it("hosts.all + resolved + test", () => {
    expect(qk.hosts.all).toEqual(["hosts"]);
    expect(qk.hosts.resolved("home")).toEqual(["hosts", "resolved", "home"]);
    expect(qk.hosts.test("home")).toEqual(["hosts", "test", "home"]);
  });
  it("settings", () => {
    expect(qk.settings).toEqual(["settings"]);
  });
});
