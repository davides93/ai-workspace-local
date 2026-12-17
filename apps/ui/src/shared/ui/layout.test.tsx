import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { FormSection, FormSections } from "./FormSection";
import { Panel } from "./layout";

describe("Panel", () => {
  it("defaults to heading level 2 and supports levels 1, 2, and 3", () => {
    const { rerender } = render(<Panel title="Dettaglio">Contenuto</Panel>);
    expect(screen.getByRole("heading", { level: 2, name: "Dettaglio" })).toBeInTheDocument();

    rerender(<Panel title="Dettaglio mobile" headingLevel={1}>Contenuto</Panel>);
    expect(screen.getByRole("heading", { level: 1, name: "Dettaglio mobile" })).toBeInTheDocument();

    rerender(<Panel title="Sottopannello" headingLevel={3}>Contenuto</Panel>);
    expect(screen.getByRole("heading", { level: 3, name: "Sottopannello" })).toBeInTheDocument();
  });

  it("renders backAction as a sibling before the heading so links are never nested inside headings", () => {
    const { container } = render(
      <Panel
        headingLevel={1}
        backAction={<a href="#/agents" className="md-back">Agenti</a>}
        title="Coder"
      >
        Corpo
      </Panel>,
    );
    const heading = screen.getByRole("heading", { level: 1, name: "Coder" });
    const link = screen.getByRole("link", { name: "Agenti" });
    expect(heading.contains(link)).toBe(false);
    const head = container.querySelector(".panel-head") as HTMLElement;
    const children = [...head.children];
    expect(children.indexOf(link)).toBeLessThan(children.indexOf(heading));
  });
});

describe("FormSections", () => {
  it("defaults section headings to level 3 and cascades headingLevel={2} via context", () => {
    const { rerender } = render(
      <FormSections>
        <FormSection id="a" title="Identità">Campi</FormSection>
      </FormSections>,
    );
    expect(screen.getByRole("heading", { level: 3, name: "Identità" })).toBeInTheDocument();

    rerender(
      <FormSections headingLevel={2}>
        <FormSection id="a" title="Identità">Campi</FormSection>
        <FormSection id="b" title="Dettaglio" headingLevel={3}>Sottosezione</FormSection>
      </FormSections>,
    );
    expect(screen.getByRole("heading", { level: 2, name: "Identità" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 3, name: "Dettaglio" })).toBeInTheDocument();
  });
});
