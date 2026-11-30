import { describe, it, expect } from "vitest";
import { useState } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Combobox } from "./Combobox";

const hosts = ["gs.dev", "gs.test", "rg.gitlab"];

/** The combobox is controlled — the parent owns the value. A test that
 *  does not own it would never see the filtering work. */
function TestCombobox({ emptyLabel }: { emptyLabel?: string }) {
  const [value, setValue] = useState("");
  return (
    <Combobox
      id="host"
      value={value}
      onChange={setValue}
      options={hosts}
      emptyLabel={emptyLabel}
    />
  );
}

describe("Combobox", () => {
  it("opens the list on focus and lists every option", async () => {
    render(<TestCombobox />);
    await userEvent.click(screen.getByRole("combobox"));
    expect(screen.getByRole("option", { name: "gs.dev" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "rg.gitlab" })).toBeInTheDocument();
  });

  it("filters the options as you type", async () => {
    render(<TestCombobox />);
    const input = screen.getByRole("combobox");
    await userEvent.click(input);
    await userEvent.type(input, "gitlab");
    expect(screen.queryByRole("option", { name: "gs.dev" })).not.toBeInTheDocument();
    expect(screen.getByRole("option", { name: "rg.gitlab" })).toBeInTheDocument();
  });

  it("highlights an option under the mouse — the feedback the datalist could not give", async () => {
    render(<TestCombobox />);
    await userEvent.click(screen.getByRole("combobox"));
    const option = screen.getByRole("option", { name: "rg.gitlab" });
    expect(option).toHaveAttribute("aria-selected", "false");
    await userEvent.hover(option);
    expect(option).toHaveAttribute("aria-selected", "true");
  });

  it("picks an option on click", async () => {
    render(<TestCombobox />);
    const input = screen.getByRole("combobox");
    await userEvent.click(input);
    await userEvent.click(screen.getByRole("option", { name: "gs.test" }));
    expect(input).toHaveValue("gs.test");
    // The list closes after the pick.
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("picks the highlighted option with the keyboard", async () => {
    render(<TestCombobox />);
    const input = screen.getByRole("combobox");
    await userEvent.click(input);
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(input).toHaveValue("gs.test");
  });

  it("closes on Escape without picking anything", async () => {
    render(<TestCombobox />);
    const input = screen.getByRole("combobox");
    await userEvent.click(input);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(input).toHaveValue("");
  });

  it("says so when nothing matches", async () => {
    render(<TestCombobox emptyLabel="nothing here" />);
    const input = screen.getByRole("combobox");
    await userEvent.click(input);
    await userEvent.type(input, "zzz");
    expect(screen.getByText("nothing here")).toBeInTheDocument();
  });
});
