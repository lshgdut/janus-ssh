import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { I18nextProvider } from "react-i18next";
import { i18n } from "@/i18n";
import { Sidebar } from "./Sidebar";

describe("Sidebar", () => {
  it("renders the brand and three nav links", () => {
    render(
      <I18nextProvider i18n={i18n}>
        <MemoryRouter initialEntries={["/profiles"]}>
          <Sidebar />
        </MemoryRouter>
      </I18nextProvider>
    );
    expect(screen.getByText("Janus SSH")).toBeInTheDocument();
    expect(screen.getByText("Profiles")).toBeInTheDocument();
    expect(screen.getByText("SSH Hosts")).toBeInTheDocument();
    expect(screen.getByText("Settings")).toBeInTheDocument();
  });
});
