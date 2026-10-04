import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { ErrorBanner } from "./ErrorBanner";

describe("ErrorBanner", () => {
  it("renders null when error is null", () => {
    const { container } = render(
      <I18nextProvider i18n={i18n}>
        <ErrorBanner error={null} onDismiss={() => {}} />
      </I18nextProvider>
    );
    expect(container.firstChild).toBeNull();
  });

  it("renders error message and dismisses on click", async () => {
    const onDismiss = vi.fn();
    render(
      <I18nextProvider i18n={i18n}>
        <ErrorBanner error={new Error("boom")} onDismiss={onDismiss} />
      </I18nextProvider>
    );
    expect(screen.getByText("boom")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button"));
    expect(onDismiss).toHaveBeenCalled();
  });
});
