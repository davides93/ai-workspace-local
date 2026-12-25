import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { OutputSection } from "./OutputSection";

describe("OutputSection", () => {
  it("builds a flat object schema visually and syncs cleanly with JSON mode", () => {
    const onChange = vi.fn();
    const onError = vi.fn();
    render(<OutputSection agent={{}} onChange={onChange} onError={onError} />);

    fireEvent.click(screen.getByRole("button", { name: /Aggiungi campo/i }));
    fireEvent.change(screen.getByLabelText("Nome del campo 1"), { target: { value: "summary" } });
    fireEvent.change(screen.getByLabelText("Tipo del campo 1"), { target: { value: "string" } });
    fireEvent.change(screen.getByLabelText("Descrizione del campo 1"), { target: { value: "Short summary" } });
    fireEvent.click(screen.getByLabelText(/Obbligatorio/i));

    const lastSchema = onChange.mock.calls.at(-1)?.[0]?.output_schema;
    expect(lastSchema).toEqual({
      type: "object",
      properties: { summary: { type: "string", description: "Short summary" } },
      required: ["summary"],
    });

    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ag-schema") as HTMLTextAreaElement;
    expect(JSON.parse(textarea.value)).toEqual(lastSchema);
  });

  it("blocks switching from JSON to Visual on invalid JSON or invalid schema type", () => {
    const onChange = vi.fn();
    const onError = vi.fn();
    render(
      <OutputSection
        agent={{ output_schema: { type: "object", properties: { ok: { type: "boolean" } } } }}
        onChange={onChange}
        onError={onError}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ag-schema") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '{"type": "ghost"}' } });

    expect(onError).toHaveBeenLastCalledWith(expect.stringMatching(/ghost/));
    fireEvent.click(screen.getByRole("button", { name: "Visuale" }));
    // Still in JSON mode because schema is invalid
    expect(document.getElementById("ag-schema")).toBeInTheDocument();
  });

  it("opens in JSON mode with a notice when an existing schema uses advanced keywords like oneOf", () => {
    const advanced = { oneOf: [{ type: "string" }, { type: "number" }] };
    render(<OutputSection agent={{ output_schema: advanced }} onChange={vi.fn()} onError={vi.fn()} />);

    expect(document.getElementById("ag-schema")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(/oneOf/);
  });

  it("clears parent schemaError via onError(null) when unmounted", () => {
    const onError = vi.fn();
    const { unmount } = render(<OutputSection agent={{}} onChange={vi.fn()} onError={onError} />);

    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ag-schema") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "{invalid json" } });

    expect(onError).toHaveBeenLastCalledWith(expect.any(String));
    onError.mockClear();

    unmount();
    expect(onError).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledWith(null);
  });
});
