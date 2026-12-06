import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSettings, useUpdateSettings } from "@/lib/query/settings";
import { writeLanguage } from "@/lib/language";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { AppSettings, Theme } from "@/lib/schemas";

/** A row of a settings panel: the label on the left, the control on the
 *  right. */
function Row({
  id,
  label,
  children,
}: {
  id: string;
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-4 px-3 py-2.5">
      <Label htmlFor={id} className="text-body font-normal text-fg-1">
        {label}
      </Label>
      {children}
    </div>
  );
}

/** A labelled switch. */
function Toggle({
  id,
  label,
  checked,
  onChange,
}: {
  id: string;
  label: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <Row id={id} label={label}>
      <Switch id={id} checked={checked} onCheckedChange={onChange} />
    </Row>
  );
}

/** A labelled number field. `null` means "empty" — the backoff's attempt
 *  limit uses it for "unlimited".
 *
 *  The field keeps its own draft and commits on blur: a controlled input
 *  bound to the settings would write on every keystroke — three writes
 *  for "500", and the last one is the only one that matters. */
function NumberField({
  id,
  label,
  value,
  step,
  onChange,
}: {
  id: string;
  label: string;
  value: number | null;
  step?: string;
  onChange: (value: number | null) => void;
}) {
  const [draft, setDraft] = useState(value === null ? "" : String(value));

  // The server is the truth when it changes under us (the settings were
  // reloaded, or another writer changed them).
  useEffect(() => {
    setDraft(value === null ? "" : String(value));
  }, [value]);

  const commit = () => {
    const next = draft.trim() === "" ? null : Number(draft);
    onChange(next);
  };

  return (
    <Row id={id} label={label}>
      <Input
        id={id}
        type="number"
        step={step}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        className="w-40"
      />
    </Row>
  );
}

/** A labelled text field that commits on blur — same reasoning as the
 *  number field: a write per keystroke is a write per keystroke. */
function TextField({
  id,
  label,
  value,
  onChange,
}: {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const [draft, setDraft] = useState(value);

  useEffect(() => {
    setDraft(value);
  }, [value]);

  return (
    <Row id={id} label={label}>
      <Input
        id={id}
        type="text"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => onChange(draft)}
        className="w-72 font-mono"
      />
    </Row>
  );
}

/** A titled group of rows, in a panel. */
function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="space-y-2">
      <h3 className="text-section text-fg-1">{title}</h3>
      <div className="divide-y divide-border rounded-panel border border-border bg-surface">
        {children}
      </div>
    </section>
  );
}

export function SettingsView() {
  const { t, i18n } = useTranslation();
  const { data, isLoading, error } = useSettings();
  const updateSettings = useUpdateSettings();

  if (isLoading) {
    return <p className="p-6 text-body text-fg-3">{t("common.loading")}</p>;
  }
  if (error || !data) {
    return (
      <p className="p-6 text-body text-danger-text">
        {String((error as Error)?.message ?? error ?? "Failed to load settings")}
      </p>
    );
  }

  const patchGeneral = (patch: Partial<AppSettings["general"]>) =>
    updateSettings.mutate({ general: { ...data.general, ...patch } });
  const patchSsh = (patch: Partial<AppSettings["ssh"]>) =>
    updateSettings.mutate({ ssh: { ...data.ssh, ...patch } });
  const patchTunnel = (patch: Partial<AppSettings["tunnel"]>) =>
    updateSettings.mutate({ tunnel: { ...data.tunnel, ...patch } });
  const patchBackoff = (patch: Partial<AppSettings["tunnel"]["backoff_policy"]>) =>
    updateSettings.mutate({
      tunnel: {
        ...data.tunnel,
        backoff_policy: { ...data.tunnel.backoff_policy, ...patch },
      },
    });

  return (
    <div className="max-w-3xl space-y-6 p-6">
      <h2 className="text-page text-fg-1">{t("settings.title")}</h2>

      <Section title={t("settings.general")}>
        <Toggle
          id="launch-at-login"
          label={t("settings.launchAtLogin")}
          checked={data.general.launch_at_login}
          onChange={(v) => patchGeneral({ launch_at_login: v })}
        />
        <Toggle
          id="show-menu-bar-icon"
          label={t("settings.showMenuBarIcon")}
          checked={data.general.show_menu_bar_icon}
          onChange={(v) => patchGeneral({ show_menu_bar_icon: v })}
        />
        <Toggle
          id="quit-on-window-close"
          label={t("settings.quitOnWindowClose")}
          checked={data.general.quit_on_window_close}
          onChange={(v) => patchGeneral({ quit_on_window_close: v })}
        />
      </Section>

      <Section title={t("settings.ssh")}>
        <TextField
          id="ssh-config-path"
          label={t("settings.sshConfigPath")}
          value={data.ssh.config_path}
          onChange={(v) => patchSsh({ config_path: v })}
        />
        <Toggle
          id="resolve-includes"
          label={t("settings.resolveIncludes")}
          checked={data.ssh.resolve_includes}
          onChange={(v) => patchSsh({ resolve_includes: v })}
        />
      </Section>

      <Section title={t("settings.tunnel")}>
        <Toggle
          id="default-auto-reconnect"
          label={t("settings.defaultAutoReconnect")}
          checked={data.tunnel.default_auto_reconnect}
          onChange={(v) => patchTunnel({ default_auto_reconnect: v })}
        />
        <Toggle
          id="default-port-conflict-check"
          label={t("settings.defaultPortConflictCheck")}
          checked={data.tunnel.default_port_conflict_check}
          onChange={(v) => patchTunnel({ default_port_conflict_check: v })}
        />
        <Toggle
          id="exit-on-forward-failure"
          label={t("settings.exitOnForwardFailure")}
          checked={data.tunnel.exit_on_forward_failure}
          onChange={(v) => patchTunnel({ exit_on_forward_failure: v })}
        />
        <NumberField
          id="backoff-initial-delay"
          label={t("settings.backoffInitialDelay")}
          value={data.tunnel.backoff_policy.initial_delay_ms}
          onChange={(v) => patchBackoff({ initial_delay_ms: v ?? 0 })}
        />
        <NumberField
          id="backoff-multiplier"
          label={t("settings.backoffMultiplier")}
          step="0.1"
          value={data.tunnel.backoff_policy.multiplier}
          onChange={(v) => patchBackoff({ multiplier: v ?? 1 })}
        />
        <NumberField
          id="backoff-max-delay"
          label={t("settings.backoffMaxDelay")}
          value={data.tunnel.backoff_policy.max_delay_ms}
          onChange={(v) => patchBackoff({ max_delay_ms: v ?? 0 })}
        />
        <NumberField
          id="backoff-max-attempts"
          label={t("settings.backoffMaxAttempts")}
          value={data.tunnel.backoff_policy.max_attempts}
          onChange={(v) => patchBackoff({ max_attempts: v })}
        />
      </Section>

      <Section title={t("settings.appearance")}>
        <Row id="theme" label={t("settings.theme")}>
          <Select
            value={data.general.theme}
            onValueChange={(value) => patchGeneral({ theme: value as Theme })}
          >
            <SelectTrigger id="theme" className="w-48">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="System">{t("settings.systemTheme")}</SelectItem>
              <SelectItem value="Light">{t("settings.light")}</SelectItem>
              <SelectItem value="Dark">{t("settings.dark")}</SelectItem>
            </SelectContent>
          </Select>
        </Row>

        <Row id="lang" label={t("settings.language")}>
          <Select
            // Controlled — `i18n.language` is the single source of truth.
            // It used to carry a `defaultValue` as well, which React warns
            // about ("must be either controlled or uncontrolled").
            value={i18n.language}
            onValueChange={(value) => {
              // The language is not in settings.json — it is an i18next
              // concern, so it lives in the webview's storage (see
              // src/lib/language.ts). Without the write it reset to
              // English on every launch.
              writeLanguage(value);
              void i18n.changeLanguage(value);
            }}
          >
            <SelectTrigger id="lang" className="w-48">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="en">{t("settings.english")}</SelectItem>
              <SelectItem value="zh">{t("settings.chinese")}</SelectItem>
            </SelectContent>
          </Select>
        </Row>
      </Section>
    </div>
  );
}
