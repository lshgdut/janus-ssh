import { describe, it, expect, vi, beforeEach } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { getSettings, updateSettings } from "./settings";

const validSettings = {
  version: 1,
  general: { launch_at_login: false, show_menu_bar_icon: true,
             quit_on_window_close: false, theme: "System" as const },
  ssh: { config_path: "~/.ssh/config", resolve_includes: true },
  tunnel: {
    default_auto_reconnect: true,
    default_port_conflict_check: true,
    exit_on_forward_failure: true,
    backoff_policy: { initial_delay_ms: 1000, multiplier: 2.0,
                      max_delay_ms: 30000, max_attempts: null },
  },
};

beforeEach(() => invokeMock.mockReset());

describe("settings commands", () => {
  it("getSettings invokes 'get_settings' and parses", async () => {
    invokeMock.mockResolvedValueOnce(validSettings);
    const out = await getSettings();
    expect(out.general.theme).toBe("System");
    expect(invokeMock).toHaveBeenCalledWith("get_settings");
  });

  it("updateSettings passes the full settings object", async () => {
    invokeMock.mockResolvedValueOnce(null);
    await updateSettings(validSettings);
    expect(invokeMock).toHaveBeenCalledWith("update_settings",
      { settings: validSettings });
  });
});
