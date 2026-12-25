import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { useInlineFocus } from "./useInlineFocus";

function EditorHarness({ initialOpen = false }: { initialOpen?: boolean }) {
  const [open, setOpen] = useState(initialOpen);
  const { triggerRef, targetRef } = useInlineFocus<HTMLButtonElement, HTMLInputElement>(open);

  return (
    <div>
      {open ? (
        <div>
          <input ref={targetRef} aria-label="Edit value" />
          <button type="button" onClick={() => setOpen(false)}>
            Cancel
          </button>
        </div>
      ) : (
        <button ref={triggerRef} type="button" onClick={() => setOpen(true)}>
          Edit
        </button>
      )}
      <button type="button" onClick={() => setOpen(false)}>
        External close
      </button>
    </div>
  );
}

function ContainerHarness() {
  const [open, setOpen] = useState(false);
  const { triggerRef, targetRef } = useInlineFocus<HTMLButtonElement, HTMLDivElement>(open);

  return (
    <div>
      {!open && (
        <button ref={triggerRef} type="button" onClick={() => setOpen(true)}>
          Add item
        </button>
      )}
      {open && (
        <div ref={targetRef}>
          <h2>New item</h2>
          <button type="button">First option</button>
          <button type="button" onClick={() => setOpen(false)}>
            Close
          </button>
        </div>
      )}
    </div>
  );
}

describe("useInlineFocus", () => {
  it("moves focus to the inline input on open and restores focus to the trigger on close", async () => {
    const user = userEvent.setup();
    render(<EditorHarness />);

    const editBtn = screen.getByRole("button", { name: "Edit" });
    editBtn.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Edit value" }));

    const cancelBtn = screen.getByRole("button", { name: "Cancel" });
    cancelBtn.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Edit" }));
  });

  it("focuses the first focusable descendant when targetRef points to a container", async () => {
    const user = userEvent.setup();
    render(<ContainerHarness />);

    await user.click(screen.getByRole("button", { name: "Add item" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "First option" }));

    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add item" }));
  });

  it("does not steal focus on initial mount or when closed from an unrelated control", async () => {
    const user = userEvent.setup();
    render(<EditorHarness initialOpen />);
    expect(document.activeElement).toBe(document.body);

    const externalClose = screen.getByRole("button", { name: "External close" });
    await user.click(externalClose);
    expect(document.activeElement).toBe(externalClose);
  });
});
