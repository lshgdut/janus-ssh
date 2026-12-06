import { Fragment } from "react";
import { useTranslation } from "react-i18next";
import type { SshHost } from "@/lib/schemas";

interface Props {
  host: SshHost;
}

/**
 * Where `ssh <alias>` would actually connect.
 *
 * `ssh` uses the alias as the host name when the config sets no `HostName`,
 * so a host with no `HostName` shows its alias there — that is what ssh
 * would dial, and an empty string would read as "nowhere". The port is
 * omitted when the config does not set one: `ssh` would use 22, and saying
 * so on every row is noise.
 */
function destination(host: SshHost): string {
  const name = host.hostname ?? host.alias;
  const user = host.user ? `${host.user}@` : "";
  const port = host.port ? `:${host.port}` : "";
  return `${user}${name}${port}`;
}

/**
 * One host of `~/.ssh/config`.
 *
 * The options the config did **not** set are left out rather than shown as
 * "none": a row with seven labelled rows of mostly empties is harder to
 * read than one that only says what the config actually says.
 */
export function HostRow({ host }: Props) {
  const { t } = useTranslation();

  const details: { label: string; value: string }[] = [];
  if (host.identity_files.length > 0) {
    details.push({
      label: t("hosts.identityFiles"),
      value: host.identity_files.join(", "),
    });
  }
  if (host.proxy_jump) {
    details.push({ label: t("hosts.proxyJump"), value: host.proxy_jump });
  }
  if (host.forward_agent !== null) {
    details.push({
      label: t("hosts.forwardAgent"),
      value: t(host.forward_agent ? "hosts.yes" : "hosts.no"),
    });
  }
  if (host.server_alive_interval !== null) {
    details.push({
      label: t("hosts.serverAliveInterval"),
      value: String(host.server_alive_interval),
    });
  }

  return (
    <div
      data-testid={`host-row-${host.alias}`}
      className="rounded-panel border border-border bg-surface px-3 py-card-y transition-[border-color,box-shadow] hover:border-border-strong hover:shadow-v7-sm"
    >
      <div className="flex items-baseline justify-between gap-4">
        <h3 className="truncate text-strong text-fg-1">{host.alias}</h3>
        <p className="shrink-0 break-all font-mono text-caption text-fg-2">
          {destination(host)}
        </p>
      </div>

      {details.length > 0 && (
        <dl className="mt-2 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-caption">
          {details.map((detail) => (
            <Fragment key={detail.label}>
              <dt className="text-fg-3">{detail.label}</dt>
              <dd className="break-all font-mono text-fg-1">{detail.value}</dd>
            </Fragment>
          ))}
        </dl>
      )}
    </div>
  );
}
