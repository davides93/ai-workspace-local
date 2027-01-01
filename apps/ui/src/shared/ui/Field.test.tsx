import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Field, FieldError, FieldGroup, Input, RangeInput, Select, Textarea } from "./Field";
import { Segmented } from "./Segmented";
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

  it("renders a decorative aria-hidden asterisk and propagates required and aria-required to Input, Select, and Textarea", () => {
    render(
      <>
        <Field label="API Key" htmlFor="api-key" required>
          <Input id="api-key" />
        </Field>
        <Field label="Region" htmlFor="region" required>
          <Select id="region">
            <option value="eu">EU</option>
          </Select>
        </Field>
        <Field label="Prompt" htmlFor="prompt" required>
          <Textarea id="prompt" />
        </Field>
      </>,
    );

    for (const [id, labelText] of [
      ["api-key", "API Key"],
      ["region", "Region"],
      ["prompt", "Prompt"],
    ] as const) {
      const control = document.getElementById(id)!;
      expect(control).toBeRequired();
      expect(control).toHaveAttribute("aria-required", "true");
      const label = document.querySelector(`label[for="${id}"]`)!;
      expect(label.textContent).toBe(`${labelText} *`);
      const star = label.querySelector("span[aria-hidden='true']");
      expect(star).not.toBeNull();
      expect(star?.textContent?.trim()).toBe("*");
    }
  });

  it("supports labelHidden, invalid override, and externalErrorId on Field", () => {
    render(
      <>
        <Field label="Step ID" htmlFor="step-id" labelHidden externalErrorId="ext-err">
          <Input id="step-id" />
        </Field>
        <FieldError id="ext-err" message="Duplicate step ID" />
        <Field label="Soft warning" htmlFor="soft-warn" externalErrorId="ext-warn" invalid={false}>
          <Input id="soft-warn" />
        </Field>
        <FieldError id="ext-warn" message="Non-blocking warning" tone="warn" />
      </>,
    );

    const hiddenLabel = document.querySelector('label[for="step-id"]')!;
    expect(hiddenLabel).toHaveClass("sr-only");
    const stepInput = document.getElementById("step-id")!;
    expect(stepInput).toHaveAttribute("aria-invalid", "true");
    expect(stepInput).toHaveAttribute("aria-describedby", "ext-err");

    const warnInput = document.getElementById("soft-warn")!;
    expect(warnInput).not.toHaveAttribute("aria-invalid");
    expect(warnInput).toHaveAttribute("aria-describedby", "ext-warn");
  });

  it("applies labelClassName to the Field label while preserving FieldContext linkage", () => {
    render(
      <Field label="Routing" htmlFor="routing-select" labelClassName="eyebrow" hint="Applies to this chat">
        <Select id="routing-select">
          <option value="local">Local</option>
        </Select>
      </Field>,
    );

    const label = document.querySelector('label[for="routing-select"]')!;
    const select = screen.getByLabelText("Routing");
    const hint = screen.getByText("Applies to this chat");
    expect(label).toHaveClass("eyebrow");
    expect(select).toHaveAttribute("aria-describedby", hint.id);
  });

  it("links Segmented aria-describedby both standalone and merged with FieldContext", () => {
    render(
      <>
        <span id="standalone-hint">Standalone helper</span>
        <Segmented
          label="Masking"
          aria-describedby="standalone-hint"
          value="mask"
          onChange={vi.fn()}
          options={[
            { id: "mask", label: "Mask" },
            { id: "off", label: "Off" },
          ]}
        />
        <span id="extra-seg-hint">Extra context</span>
        <Field label="Policy" hint="Field helper" error="Field error">
          <Segmented
            label="Policy"
            aria-describedby="extra-seg-hint"
            value="ask"
            onChange={vi.fn()}
            options={[
              { id: "ask", label: "Ask" },
              { id: "block", label: "Block" },
            ]}
          />
        </Field>
      </>,
    );

    const standaloneGroup = screen.getByRole("group", { name: "Masking" });
    expect(standaloneGroup).toHaveAttribute("aria-describedby", "standalone-hint");

    const fieldGroup = screen.getByRole("group", { name: "Policy" });
    const fieldHint = screen.getByText("Field helper");
    const fieldError = screen.getByRole("alert");
    expect((fieldGroup.getAttribute("aria-describedby") ?? "").split(" ")).toEqual([
      fieldError.id,
      "extra-seg-hint",
      fieldHint.id,
    ]);
  });

  it("wires RangeInput with aria-describedby (error, caller, hint), aria-invalid, and valueText", () => {
    render(
      <>
        <span id="range-extra">Scale note</span>
        <Field label="Temperature" htmlFor="temp-range" hint="0.0 to 2.0" error="Out of range">
          <RangeInput
            id="temp-range"
            min={0}
            max={2}
            step={0.1}
            defaultValue={0.7}
            aria-describedby="range-extra"
            valueText="0.7"
          />
        </Field>
        <Field label="Default range" htmlFor="plain-range">
          <RangeInput id="plain-range" min={0} max={10} defaultValue={5} valueText="" />
        </Field>
      </>,
    );

    const slider = screen.getByRole("slider", { name: "Temperature" });
    const hint = screen.getByText("0.0 to 2.0");
    const error = screen.getByRole("alert");
    expect(slider).toHaveAttribute("aria-invalid", "true");
    expect(slider).toHaveAttribute("aria-valuetext", "0.7");
    expect((slider.getAttribute("aria-describedby") ?? "").split(" ")).toEqual([error.id, "range-extra", hint.id]);

    const plainSlider = screen.getByRole("slider", { name: "Default range" });
    expect(plainSlider).not.toHaveAttribute("aria-valuetext");
    expect(plainSlider).not.toHaveAttribute("aria-invalid");
    expect(plainSlider).not.toHaveAttribute("aria-describedby");
  });

  it("propagates required and aria-required to Toggle from FieldContext and explicit props", () => {
    render(
      <>
        <Field label="Accept terms" htmlFor="terms-toggle" required>
          <Toggle id="terms-toggle" checked={false} onChange={vi.fn()} />
        </Field>
        <Toggle checked={false} onChange={vi.fn()} label="Standalone required" required />
        <Field label="Override required" htmlFor="override-toggle" required>
          <Toggle id="override-toggle" checked={false} onChange={vi.fn()} aria-required={false} />
        </Field>
      </>,
    );

    expect(screen.getByRole("switch", { name: "Accept terms" })).toHaveAttribute("aria-required", "true");
    expect(screen.getByRole("switch", { name: "Standalone required" })).toHaveAttribute("aria-required", "true");
    expect(screen.getByRole("switch", { name: "Override required" })).toHaveAttribute("aria-required", "false");
  });

  it("renders inline Field layout with label and control in a row while preserving hint, error, and ARIA links", () => {
    const { container } = render(
      <Field
        layout="inline"
        label="Allow telemetry"
        htmlFor="telemetry-switch"
        required
        hint="Opt-in anonymous metrics"
        error="Selection required"
      >
        <Toggle id="telemetry-switch" checked={false} onChange={vi.fn()} />
      </Field>,
    );

    expect(container.querySelector(".field.field-inline .field-inline-row")).not.toBeNull();
    const toggle = screen.getByRole("switch", { name: "Allow telemetry" });
    const hint = screen.getByText("Opt-in anonymous metrics");
    const error = screen.getByRole("alert");
    expect(toggle).toHaveAttribute("aria-required", "true");
    expect(toggle).toHaveAttribute("aria-invalid", "true");
    expect(toggle).toHaveAttribute("aria-describedby", `${error.id} ${hint.id}`);
  });
});

describe("FieldError", () => {
  it("renders a single error with role=alert and stable id, and a warning with role=status", () => {
    render(
      <>
        <FieldError message="Required field" />
        <FieldError id="warn-1" message="Duplicate entry" tone="warn" />
      </>,
    );

    const alert = screen.getByRole("alert");
    expect(alert.id).toBeTruthy();
    expect(alert).toHaveClass("field-error");
    expect(alert).toHaveTextContent("Required field");

    const status = screen.getByRole("status");
    expect(status.id).toBe("warn-1");
    expect(status).toHaveClass("row-warn");
    expect(status).toHaveTextContent("Duplicate entry");
  });

  it("renders a list when given multiple messages and renders nothing when empty", () => {
    const { container } = render(
      <>
        <FieldError id="multi-err" message={["First error", "Second error"]} />
        <FieldError message={[]} />
        <FieldError message={null} />
      </>,
    );

    const alert = screen.getByRole("alert");
    expect(alert.tagName).toBe("UL");
    expect(alert.id).toBe("multi-err");
    expect(alert.querySelectorAll("li")).toHaveLength(2);
    expect(container.querySelectorAll("[role]")).toHaveLength(1);
  });
});

describe("FieldGroup", () => {
  it("wires fieldset aria-invalid and aria-describedby to hint and FieldError", () => {
    render(
      <FieldGroup legend="Branch targets" hint="Pick at least one" error="Missing target step">
        <button type="button">step-1</button>
      </FieldGroup>,
    );

    const group = screen.getByRole("group", { name: "Branch targets" });
    const hint = screen.getByText("Pick at least one");
    const alert = screen.getByRole("alert");
    expect(group.tagName).toBe("FIELDSET");
    expect(group).toHaveAttribute("aria-invalid", "true");
    expect(group).toHaveAttribute("aria-describedby", `${alert.id} ${hint.id}`);
  });

  it("does not mark fieldset invalid for warning tone", () => {
    render(
      <FieldGroup legend="Branch targets" error="Branch is empty" errorTone="warn">
        <button type="button">step-1</button>
      </FieldGroup>,
    );

    const group = screen.getByRole("group", { name: "Branch targets" });
    const status = screen.getByRole("status");
    expect(group).not.toHaveAttribute("aria-invalid");
    expect(group).toHaveAttribute("aria-describedby", status.id);
  });
});
