import { describe, it, expect, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { HostsView } from "./HostsView";

vi.mock("@/lib/query/ssh-config", () => ({ useSshHosts: vi.fn() }));

import { useSshHosts } from "@/lib/query/ssh-config";
import type { SshHost } from "@/lib/schemas";

function wrap(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <I18nextProvider i18n={i18n}>{node}</I18nextProvider>
    </QueryClientProvider>
  );
}

/** The query hook's return value, narrowed to what the view reads. */
function mockHosts(
  state: Partial<Pick<ReturnType<typeof useSshHosts>, "data" | "isLoading" | "isError" | "error">>
) {
  vi.mocked(useSshHosts).mockReturnValue({
    data: undefined,
    isLoading: false,
    isError: false,
    error: null,
    ...state,
  } as unknown as ReturnType<typeof useSshHosts>);
}

/** A host with nothing but its alias — the shape `Host *` alone produces. */
const bare: SshHost = {
  alias: "bastion",
  user: null,
  hostname: null,
  port: null,
  identity_files: [],
  proxy_jump: null,
  forward_agent: null,
  server_alive_interval: null,
};

const full: SshHost = {
  alias: "prod",
  user: "gopher",
  hostname: "p.example.com",
  port: 2222,
  identity_files: ["~/.ssh/id_ed25519", "~/.ssh/id_rsa"],
  proxy_jump: "bastion",
  forward_agent: true,
  server_alive_interval: 60,
};

describe("HostsView", () => {
  it("shows the empty state when the config names no host", async () => {
    mockHosts({ data: [] });
    render(wrap(<HostsView />));
    await waitFor(() =>
      expect(screen.getByText(/No hosts in ~\/\.ssh\/config/i)).toBeInTheDocument()
    );
  });

  it("shows the loading state while the hosts are being read", () => {
    mockHosts({ isLoading: true });
    render(wrap(<HostsView />));
    expect(screen.getByText(/Loading/i)).toBeInTheDocument();
  });

  it("shows the error the engine reported, and dismisses it", async () => {
    mockHosts({ isError: true, error: new Error("no such file") });
    render(wrap(<HostsView />));

    const banner = await screen.findByRole("alert");
    expect(banner).toHaveTextContent("no such file");

    await userEvent.click(screen.getByRole("button", { name: /dismiss/i }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("renders a row per host and counts them", async () => {
    mockHosts({ data: [bare, full] });
    render(wrap(<HostsView />));

    await waitFor(() =>
      expect(screen.getByTestId("host-row-bastion")).toBeInTheDocument()
    );
    expect(screen.getByTestId("host-row-prod")).toBeInTheDocument();
    expect(screen.getByText("2 hosts")).toBeInTheDocument();
  });

  it("says where ssh would connect", async () => {
    mockHosts({ data: [full] });
    render(wrap(<HostsView />));
    await waitFor(() =>
      expect(screen.getByText("gopher@p.example.com:2222")).toBeInTheDocument()
    );
  });

  it("falls back to the alias when the config sets no HostName", async () => {
    // `ssh` dials the alias itself when there is no `HostName` — the row
    // says so rather than showing nothing.
    mockHosts({ data: [bare] });
    render(wrap(<HostsView />));
    await waitFor(() =>
      expect(screen.getByText("bastion", { selector: "p" })).toBeInTheDocument()
    );
  });

  it("lists the options the config set", async () => {
    mockHosts({ data: [full] });
    render(wrap(<HostsView />));

    await waitFor(() =>
      expect(screen.getByText("Identity files")).toBeInTheDocument()
    );
    expect(screen.getByText("~/.ssh/id_ed25519, ~/.ssh/id_rsa")).toBeInTheDocument();
    expect(screen.getByText("Proxy jump")).toBeInTheDocument();
    expect(screen.getByText("bastion", { selector: "dd" })).toBeInTheDocument();
    expect(screen.getByText("Forward agent")).toBeInTheDocument();
    expect(screen.getByText("yes")).toBeInTheDocument();
    expect(screen.getByText("Server alive interval (s)")).toBeInTheDocument();
    expect(screen.getByText("60")).toBeInTheDocument();
  });

  it("leaves out the options the config did not set", async () => {
    // A row of mostly-empty labels is harder to read than one that only
    // says what the config actually says.
    mockHosts({ data: [bare] });
    render(wrap(<HostsView />));

    await waitFor(() =>
      expect(screen.getByTestId("host-row-bastion")).toBeInTheDocument()
    );
    expect(screen.queryByText("Identity files")).not.toBeInTheDocument();
    expect(screen.queryByText("Proxy jump")).not.toBeInTheDocument();
    expect(screen.queryByText("Forward agent")).not.toBeInTheDocument();
    expect(screen.queryByText("Server alive interval (s)")).not.toBeInTheDocument();
  });

  it("shows a forward agent that is switched off", async () => {
    // `null` means "the config says nothing" and is left out; `false`
    // means the config said `ForwardAgent no` and is shown.
    mockHosts({ data: [{ ...bare, forward_agent: false }] });
    render(wrap(<HostsView />));
    await waitFor(() => expect(screen.getByText("Forward agent")).toBeInTheDocument());
    expect(screen.getByText("no")).toBeInTheDocument();
  });
});
