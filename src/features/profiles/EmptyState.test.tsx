import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { EmptyState } from "./EmptyState";

describe("EmptyState", () => {
  it("renders the empty message", () => {
    render(
      <I18nextProvider i18n={i18n}>
        <EmptyState />
      </I18nextProvider>
    );
    expect(screen.getByText(/No profiles yet/i)).toBeInTheDocument();
  });
});
