import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Field, Input, Select, Textarea } from "./Field";
import { TagInput } from "./TagInput";
import { Toggle } from "./Toggle";

describe("Field ARIA auto-wiring", () => {
  it("generates unique hint and error IDs and binds aria-describedby (error before hint) and aria-invalid on Input", () => {
    render(
      <Field label="Username" htmlFor="u-name" hint="Letters and digits only" error="Username is required">
        <Input id="u-name" />
      </Field>,
    );

    const input = screen.getByLabelText("Username");
    const hint = screen.getByText("Letters and digits only");
    const error = screen.getByRole("alert");

    expect(hint.id).toBeTruthy();
    expect(error.id).toBeTruthy();
    expect(hint.id).not.toBe(error.id);
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", `${error.id} ${hint.id}`);
  });

  it("omits aria-describedby and aria-invalid when neither hint nor error is rendered", () => {
    render(
      <Field label="Notes" htmlFor="notes">
        <Input id="notes" />
      </Field>,
    );

    const input = screen.getByLabelText("Notes");
    expect(input).not.toHaveAttribute("aria-describedby");
    expect(input).not.toHaveAttribute("aria-invalid");
  });

  it("generates a fallback controlId when htmlFor is omitted", () => {
    render(
      <Field label="Fallback field" hint="Helpful tip">
        <Input />
      </Field>,
    );

    const input = screen.getByLabelText("Fallback field");
    const hint = screen.getByText("Helpful tip");
    expect(input.id).toBeTruthy();
    expect(input).toHaveAttribute("aria-describedby", hint.id);
  });

  it("wires Select and Textarea with aria-describedby and aria-invalid from FieldContext", () => {
    render(
      <>
        <Field label="Role" htmlFor="role" hint="Pick one" error="Role required">
          <Select id="role">
            <option value="">Choose</option>
          </Select>
        </Field>
        <Field label="Bio" htmlFor="bio" hint="Short summary" error="Too long">
          <Textarea id="bio" />
        </Field>
      </>,
    );

    const select = screen.getByLabelText("Role");
    const selectHint = screen.getByText("Pick one");
    const selectErr = screen.getByText("Role required");
    expect(select).toHaveAttribute("aria-invalid", "true");
    expect(select).toHaveAttribute("aria-describedby", `${selectErr.id} ${selectHint.id}`);

    const textarea = screen.getByLabelText("Bio");
    const bioHint = screen.getByText("Short summary");
    const bioErr = screen.getByText("Too long");
    expect(textarea).toHaveAttribute("aria-invalid", "true");
    expect(textarea).toHaveAttribute("aria-describedby", `${bioErr.id} ${bioHint.id}`);
    expect(selectErr.id).not.toBe(bioErr.id);
  });

  it("merges caller-supplied aria-describedby without overwriting Field IDs and allows explicit aria-invalid={false}", () => {
    render(
      <>
        <p id="extra-desc">Extra context</p>
        <Field label="Adapter" htmlFor="adapter" hint="Path to file" error="Missing file">
          <Input id="adapter" aria-describedby="extra-desc" />
          <Input id="adapter-scale" aria-label="Scale" aria-invalid={false} />
        </Field>
      </>,
    );

    const primary = screen.getByLabelText("Adapter");
    const hint = screen.getByText("Path to file");
    const error = screen.getByRole("alert");
    expect(primary).toHaveAttribute("aria-invalid", "true");
    const ids = (primary.getAttribute("aria-describedby") ?? "").split(" ");
    expect(ids).toEqual([error.id, "extra-desc", hint.id]);

    const secondary = screen.getByLabelText("Scale");
    expect(secondary).toHaveAttribute("aria-invalid", "false");
  });

  it("wires Toggle inside Field with aria-labelledby (omitting aria-label), aria-describedby, and aria-invalid", () => {
    render(
      <Field label="Enable feature" htmlFor="feat-toggle" hint="Experimental" error="Not supported">
        <Toggle id="feat-toggle" checked={false} onChange={vi.fn()} label="Enable feature" />
      </Field>,
    );

    const toggle = screen.getByRole("switch", { name: "Enable feature" });
    const label = screen.getByText("Enable feature");
    const hint = screen.getByText("Experimental");
    const error = screen.getByRole("alert");

    expect(toggle).toHaveAttribute("aria-labelledby", label.id);
    expect(toggle).not.toHaveAttribute("aria-label");
    expect(toggle).toHaveAttribute("aria-invalid", "true");
    expect(toggle).toHaveAttribute("aria-describedby", `${error.id} ${hint.id}`);
  });

  it("preserves aria-label on standalone Toggle when aria-labelledby is not passed, and omits it when aria-labelledby is passed", () => {
    render(
      <>
        <Toggle checked={false} onChange={vi.fn()} label="Standalone switch" />
        <span id="ext-label">External label</span>
        <Toggle checked={true} onChange={vi.fn()} label="Redundant" aria-labelledby="ext-label" />
      </>,
    );

    const standalone = screen.getByRole("switch", { name: "Standalone switch" });
    expect(standalone).toHaveAttribute("aria-label", "Standalone switch");
    expect(standalone).not.toHaveAttribute("aria-labelledby");

    const labelled = screen.getByRole("switch", { name: "External label" });
    expect(labelled).toHaveAttribute("aria-labelledby", "ext-label");
    expect(labelled).not.toHaveAttribute("aria-label");
  });

  it("merges TagInput describedBy with FieldContext and applies aria-invalid", () => {
    render(
      <>
        <span id="tag-extra">Custom hint</span>
        <Field label="Arguments" htmlFor="args" hint="Press Enter" error="Invalid argument">
          <TagInput id="args" label="Arguments" value={[]} onChange={vi.fn()} describedBy="tag-extra" />
        </Field>
      </>,
    );

    const input = screen.getByRole("textbox", { name: "Arguments" });
    const hint = screen.getByText("Press Enter");
    const error = screen.getByRole("alert");

    expect(input).toHaveAttribute("aria-invalid", "true");
    expect((input.getAttribute("aria-describedby") ?? "").split(" ")).toEqual([error.id, "tag-extra", hint.id]);
  });
});
