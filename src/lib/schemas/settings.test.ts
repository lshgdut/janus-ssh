import { describe, it, expect } from "vitest";
import { ThemeSchema, AppSettingsSchema } from "./settings";

describe("ThemeSchema", () => {
  it.each(["System", "Light", "Dark"])("accepts %s", (t) => {
    expect(ThemeSchema.parse(t)).toBe(t);
  });
  it("rejects lowercase (Rust outputs PascalCase)", () => {
    expect(() => ThemeSchema.parse("system")).toThrow();
  });
});

describe("AppSettingsSchema", () => {
  it("parses a full settings object", () => {
    const ok = AppSettingsSchema.parse({
      version: 1,
      general: {
        launch_at_login: false,
        show_menu_bar_icon: true,
        quit_on_window_close: false,
        theme: "System",
      },
      ssh: { config_path: "~/.ssh/config", resolve_includes: true },
      tunnel: {
        default_auto_reconnect: true,
        default_port_conflict_check: true,
        exit_on_forward_failure: true,
        backoff_policy: {
          initial_delay_ms: 1000,
          multiplier: 2.0,
          max_delay_ms: 30000,
          max_attempts: null,
        },
      },
    });
    expect(ok.general.theme).toBe("System");
  });
});
