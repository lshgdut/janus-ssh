import { describe, it, expect, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { ProfileRow } from "./ProfileRow";

const profile = {
  id: "11111111-1111-4111-8111-111111111111",
  name: "dev",
  ssh_host_alias: "home",
  forwards: [],
  behavior: { enabled: true, auto_reconnect: true, auto_start: false },
  project_id: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

function wrap(node: React.ReactNode) {
  return <I18nextProvider i18n={i18n}>{node}</I18nextProvider>;
}

describe("ProfileRow", () => {
  it("renders name and ssh host alias", () => {
    render(
      wrap(<ProfileRow profile={profile} onStart={() => {}} onStop={() => {}} />)
    );
    expect(screen.getByText("dev")).toBeInTheDocument();
    expect(screen.getByText("@home")).toBeInTheDocument();
  });

  it("emits onStart with id when Start clicked", async () => {
    const onStart = vi.fn();
    render(
      wrap(<ProfileRow profile={profile} onStart={onStart} onStop={() => {}} />)
    );
    await userEvent.click(screen.getByRole("button", { name: /start/i }));
    expect(onStart).toHaveBeenCalledWith(profile.id);
  });

  it("emits onStop with id when Stop clicked", async () => {
    const onStop = vi.fn();
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Running"
          onStart={() => {}}
          onStop={onStop}
        />
      )
    );
    await userEvent.click(screen.getByRole("button", { name: /stop/i }));
    expect(onStop).toHaveBeenCalledWith(profile.id);
  });

  it("shows Stopped for a profile the engine has never started", () => {
    render(
      wrap(<ProfileRow profile={profile} onStart={() => {}} onStop={() => {}} />)
    );
    expect(screen.getByTestId(`profile-state-${profile.id}`)).toHaveTextContent(
      "Stopped"
    );
  });

  it("shows the state the engine reports", () => {
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Running"
          onStart={() => {}}
          onStop={() => {}}
        />
      )
    );
    expect(screen.getByTestId(`profile-state-${profile.id}`)).toHaveTextContent(
      "Running"
    );
  });

  it("disables Start while the tunnel is running", () => {
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Running"
          onStart={() => {}}
          onStop={() => {}}
        />
      )
    );
    expect(screen.getByRole("button", { name: /start/i })).toBeDisabled();
    expect(screen.getByRole("button", { name: /stop/i })).toBeEnabled();
  });

  it("disables Stop while the tunnel is stopped", () => {
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Stopped"
          onStart={() => {}}
          onStop={() => {}}
        />
      )
    );
    expect(screen.getByRole("button", { name: /stop/i })).toBeDisabled();
    expect(screen.getByRole("button", { name: /start/i })).toBeEnabled();
  });

  it("marks the whole item with the state's colour, not just the chip", () => {
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Running"
          onStart={() => {}}
          onStop={() => {}}
        />
      )
    );
    const row = screen.getByTestId(`profile-row-${profile.id}`);
    expect(row.className).toContain("border-success");
    expect(row.className).toContain("bg-success-soft");
  });

  it("only outlines a tunnel that is on its way in or out", () => {
    // A card is tinted for the state it is in, not for one it is leaving —
    // a transitional tunnel gets the outline and nothing else.
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Starting"
          onStart={() => {}}
          onStop={() => {}}
        />
      )
    );
    const row = screen.getByTestId(`profile-row-${profile.id}`);
    expect(row.className).toContain("border-warning");
    expect(row.className).toContain("bg-surface");
  });

  it("asks before deleting, and deletes only once confirmed", async () => {
    const onDelete = vi.fn();
    render(
      wrap(
        <ProfileRow
          profile={profile}
          onStart={() => {}}
          onStop={() => {}}
          onDelete={onDelete}
        />
      )
    );
    await userEvent.click(screen.getByRole("button", { name: /^delete$/i }));
    expect(onDelete).not.toHaveBeenCalled();

    const dialog = await screen.findByRole("dialog");
    await userEvent.click(
      within(dialog).getByRole("button", { name: /^delete$/i })
    );
    expect(onDelete).toHaveBeenCalledWith(profile.id);
  });

  it("keeps Stop enabled in the Error state — the ssh may still be alive", () => {
    render(
      wrap(
        <ProfileRow
          profile={profile}
          state="Error"
          onStart={() => {}}
          onStop={() => {}}
        />
      )
    );
    expect(screen.getByRole("button", { name: /stop/i })).toBeEnabled();
  });
});
