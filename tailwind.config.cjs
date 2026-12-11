/** @type {import('tailwindcss').Config} */
// CommonJS on purpose: v4's `@config` loader reads a `.cjs` file as CommonJS,
// and an `export default` in here fails to load (the whole config is then
// silently dropped).
module.exports = {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    container: {
      center: true,
      padding: "1rem",
      screens: { "2xl": "1400px" },
    },
    extend: {
      // v7: one disabled opacity for every control (see index.css).
      opacity: { 45: "0.45" },
      colors: {
        border: "hsl(var(--border))",
        input: "hsl(var(--input))",
        ring: "hsl(var(--ring))",
        background: "hsl(var(--background))",
        foreground: "hsl(var(--foreground))",
        primary: {
          DEFAULT: "hsl(var(--primary))",
          foreground: "hsl(var(--primary-foreground))",
        },
        secondary: {
          DEFAULT: "hsl(var(--secondary))",
          foreground: "hsl(var(--secondary-foreground))",
        },
        destructive: {
          DEFAULT: "hsl(var(--destructive))",
          foreground: "hsl(var(--destructive-foreground))",
        },
        muted: {
          DEFAULT: "hsl(var(--muted))",
          foreground: "hsl(var(--muted-foreground))",
        },
        accent: {
          DEFAULT: "hsl(var(--accent))",
          foreground: "hsl(var(--accent-foreground))",
        },
        card: {
          DEFAULT: "hsl(var(--card))",
          foreground: "hsl(var(--card-foreground))",
        },
        popover: {
          DEFAULT: "hsl(var(--popover))",
          foreground: "hsl(var(--popover-foreground))",
        },
        // v7 design tokens (see src/index.css). A plain var() colour cannot
        // take an opacity modifier such as /50.
        app: "var(--bg-app)",
        sidebar: "var(--bg-sidebar)",
        subtle: "var(--bg-subtle)",
        selected: "var(--bg-selected)",
        surface: "var(--bg-card)",
        "border-strong": "var(--border-strong)",
        fg: {
          1: "var(--text-1)",
          2: "var(--text-2)",
          3: "var(--text-3)",
        },
        action: {
          DEFAULT: "var(--action-bg)",
          fg: "var(--action-fg)",
          hover: "var(--action-hover)",
          text: "var(--action-text)",
          soft: "var(--action-soft)",
        },
        inverse: {
          DEFAULT: "var(--inverse-bg)",
          fg: "var(--inverse-fg)",
          hover: "var(--inverse-hover)",
        },
        overlay: "var(--overlay)",
        "control-off": "var(--control-off)",
        success: {
          DEFAULT: "var(--success)",
          text: "var(--success-text)",
          soft: "var(--success-soft)",
        },
        warning: {
          DEFAULT: "var(--warning)",
          text: "var(--warning-text)",
          soft: "var(--warning-soft)",
        },
        danger: {
          DEFAULT: "var(--danger)",
          text: "var(--danger-text)",
          soft: "var(--danger-soft)",
        },
      },
      boxShadow: {
        // v7: segmented-control thumb / card hover, menus / tips, dialogs / drawers.
        "v7-sm": "var(--shadow-sm)",
        "v7-md": "var(--shadow-md)",
        "v7-lg": "var(--shadow-lg)",
      },
      // The colour for a bare `border` / `divide`. Without this Tailwind
      // falls back to light grey (#e4e4e7), which is a white line in dark mode.
      borderColor: {
        DEFAULT: "hsl(var(--border))",
      },
      borderRadius: {
        lg: "var(--radius)",
        md: "calc(var(--radius) - 2px)",
        sm: "calc(var(--radius) - 4px)",
        // v7: buttons / inputs / sidebar rows, cards / notices, dialogs / drawers.
        control: "6px",
        panel: "10px",
        dialog: "14px",
      },
      // The v7 type roles — 13px body is the density of a desktop tool.
      fontSize: {
        badge: ["var(--fs-badge)", { lineHeight: "var(--lh-badge)", fontWeight: "500" }],
        caption: ["var(--fs-caption)", { lineHeight: "var(--lh-caption)" }],
        body: ["var(--fs-body)", { lineHeight: "var(--lh-body)" }],
        strong: ["var(--fs-strong)", { lineHeight: "var(--lh-strong)", fontWeight: "500" }],
        section: ["var(--fs-section)", { lineHeight: "var(--lh-section)", fontWeight: "600" }],
        title: ["var(--fs-title)", { lineHeight: "var(--lh-title)", fontWeight: "600" }],
        page: ["var(--fs-page)", { lineHeight: "var(--lh-page)", fontWeight: "600" }],
        metric: ["24px", { lineHeight: "32px", fontWeight: "600" }],
        xs: ["var(--fs-xs)", { lineHeight: "var(--lh-xs)" }],
      },
      spacing: {
        // Buttons: control = regular, control-sm = compact.
        control: "var(--h-control)",
        "control-sm": "var(--h-control-sm)",
        "nav-row": "var(--h-nav-row)",
        "card-y": "var(--card-py)",
      },
      minHeight: {
        card: "var(--h-card)",
      },
      fontFamily: {
        sans: [
          "-apple-system",
          "BlinkMacSystemFont",
          '"SF Pro Text"',
          '"PingFang SC"',
          '"Hiragino Sans GB"',
          '"Segoe UI Variable Text"',
          '"Segoe UI"',
          '"Microsoft YaHei UI"',
          '"Microsoft YaHei"',
          "Roboto",
          '"Helvetica Neue"',
          "Arial",
          "system-ui",
          "sans-serif",
        ],
        mono: [
          "ui-monospace",
          "SFMono-Regular",
          '"SF Mono"',
          "Consolas",
          '"Liberation Mono"',
          "Menlo",
          "monospace",
        ],
      },
    },
  },
  // The enter and exit animations of Radix overlays (menus, popovers,
  // dialogs, drawers) — animate-in / fade-in-0 / slide-in-from-right-4 … —
  // now come from `tw-animate-css`, imported in `src/index.css`. v4 loads
  // CSS-first plugins that way, so there is no JS plugin left here.
};
