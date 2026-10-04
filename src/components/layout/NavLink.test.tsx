import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { NavLink } from "./NavLink";

describe("NavLink", () => {
  it("renders children and applies active class for current route", () => {
    render(
      <MemoryRouter initialEntries={["/profiles"]}>
        <NavLink to="/profiles">Profiles</NavLink>
      </MemoryRouter>
    );
    const link = screen.getByText("Profiles");
    expect(link).toHaveAttribute("aria-current", "page");
  });

  it("does not mark other routes active", () => {
    render(
      <MemoryRouter initialEntries={["/profiles"]}>
        <NavLink to="/hosts">Hosts</NavLink>
      </MemoryRouter>
    );
    expect(screen.getByText("Hosts")).not.toHaveAttribute("aria-current", "page");
  });
});
