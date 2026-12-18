import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../i18n/locale";
import { SaveBar } from "./SaveBar";

afterEach(() => {
  forceLocale("it");
});

describe("SaveBar", () => {
  it("renders nothing when clean without saving or extra children", () => {
    const { container } = render(
      <SaveBar dirty={false} onSave={vi.fn()} onDiscard={vi.fn()} />,
    );
    expect(container.firstChild).toBeNull();
    expect(screen.queryByRole("region")).not.toBeInTheDocument();
  });

  it("renders active controls and invokes callbacks when dirty", async () => {
    const user = userEvent.setup();
    const onSave = vi.fn();
    const onDiscard = vi.fn();

    render(<SaveBar dirty onSave={onSave} onDiscard={onDiscard} saveLabel="Salva regole" />);

    const region = screen.getByRole("region", { name: "Salvataggio" });
    expect(region).toHaveClass("savebar", "dirty");
    expect(screen.getByRole("status")).toHaveTextContent("Modifiche non salvate");

    const discardBtn = screen.getByRole("button", { name: "Annulla modifiche" });
    const saveBtn = screen.getByRole("button", { name: "Salva regole" });
    expect(discardBtn).toBeEnabled();
    expect(saveBtn).toBeEnabled();

    await user.click(discardBtn);
    await user.click(saveBtn);
    expect(onDiscard).toHaveBeenCalledTimes(1);
    expect(onSave).toHaveBeenCalledTimes(1);
  });

  it("renders creation controls when isNew is true even without edits", () => {
    render(<SaveBar dirty={false} isNew onSave={vi.fn()} onDiscard={vi.fn()} saveLabel="Crea agente" />);

    const region = screen.getByRole("region", { name: "Salvataggio" });
    expect(region).toHaveClass("savebar", "dirty");
    expect(screen.getByRole("status")).toHaveTextContent("Non ancora creato");
    expect(screen.getByRole("button", { name: "Annulla modifiche" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Crea agente" })).toBeEnabled();
  });

  it("shows the blocker message and disables saving when canSave is false", () => {
    render(
      <SaveBar
        dirty
        canSave={false}
        blocker="Correggi i campi evidenziati"
        onSave={vi.fn()}
        onDiscard={vi.fn()}
      />,
    );

    expect(screen.getByRole("status")).toHaveTextContent("Correggi i campi evidenziati");
    expect(screen.getByRole("button", { name: "Salva" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Annulla modifiche" })).toBeEnabled();
  });

  it("stays rendered while saving even if dirty and isNew are false", () => {
    render(<SaveBar dirty={false} saving onSave={vi.fn()} onDiscard={vi.fn()} />);

    const region = screen.getByRole("region", { name: "Salvataggio" });
    expect(region).toHaveClass("savebar", "has-extras");
    expect(screen.getByRole("button", { name: "Salvataggio…" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Annulla modifiche" })).toBeDisabled();
  });

  it("stays rendered when extra children controls are provided while clean", () => {
    render(
      <SaveBar dirty={false} onSave={vi.fn()} onDiscard={vi.fn()}>
        <button type="button">Elimina</button>
      </SaveBar>,
    );

    const region = screen.getByRole("region", { name: "Salvataggio" });
    expect(region).toHaveClass("savebar", "has-extras");
    expect(screen.getByRole("button", { name: "Elimina" })).toBeInTheDocument();
  });
});
