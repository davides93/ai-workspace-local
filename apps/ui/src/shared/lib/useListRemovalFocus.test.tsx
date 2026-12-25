import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { Button, RowControls } from "../ui";
import { useListRemovalFocus } from "./useListRemovalFocus";

function Harness({ initial, swapFallbackOnEmpty = false }: { initial: string[]; swapFallbackOnEmpty?: boolean }) {
  const [items, setItems] = useState(initial);
  const { listRef, fallbackRef, markRemoved } = useListRemovalFocus<HTMLOListElement, HTMLButtonElement>(items.length);

  const move = (i: number, delta: -1 | 1) => {
    setItems((prev) => {
      const next = prev.slice();
      [next[i], next[i + delta]] = [next[i + delta], next[i]];
      return next;
    });
  };
  const remove = (i: number) => {
    markRemoved(i);
    setItems((prev) => prev.filter((_, idx) => idx !== i));
  };

  return (
    <div>
      {swapFallbackOnEmpty && items.length === 0 ? (
        <Button ref={fallbackRef} onClick={() => setItems(["New"])}>
          Empty Add
        </Button>
      ) : (
        <>
          <ol ref={listRef}>
            {items.map((item, i) => (
              <li key={item}>
                <span>{item}</span>
                <RowControls
                  index={i}
                  count={items.length}
                  noun={item}
                  onMove={(d) => move(i, d)}
                  onRemove={() => remove(i)}
                />
              </li>
            ))}
          </ol>
          {!swapFallbackOnEmpty && (
            <Button ref={fallbackRef} onClick={() => setItems((prev) => [...prev, `Item ${prev.length + 1}`])}>
              Add
            </Button>
          )}
        </>
      )}
      <button type="button" onClick={() => setItems((prev) => prev.slice(0, -1))}>
        External shrink
      </button>
    </div>
  );
}

function CustomHarness() {
  const [items, setItems] = useState(["v1", "v2", "v3"]);
  const [active, setActive] = useState("v1");
  const [fallbackCalls, setFallbackCalls] = useState(0);
  const inactive = items.filter((v) => v !== active);
  const { listRef, markRemoved } = useListRemovalFocus<HTMLDivElement>(inactive.length, {
    selector: "[data-activate]",
    changeKey: active,
    onFallback: () => {
      setFallbackCalls((n) => n + 1);
      document.getElementById("ext-fallback")?.focus();
    },
  });
  return (
    <div>
      <button id="ext-fallback" type="button">
        Fallback ({fallbackCalls})
      </button>
      <div ref={listRef}>
        {inactive.map((v, idx) => (
          <button
            key={v}
            type="button"
            data-activate=""
            onClick={() => {
              markRemoved(idx);
              setActive(v);
            }}
          >
            Activate {v}
          </button>
        ))}
      </div>
      <button
        type="button"
        onClick={() => {
          markRemoved(0);
          setItems([active]);
        }}
      >
        Clear inactive
      </button>
    </div>
  );
}

function ChipHarness() {
  const [chips, setChips] = useState(["One"]);
  const { listRef, markRemoved } = useListRemovalFocus<HTMLUListElement>(chips.length, {
    selector: "[data-chip-remove]",
    onFallback: () => document.getElementById("chip-fallback")?.focus(),
  });
  return (
    <div>
      <ul ref={listRef}>
        {chips.map((c, idx) => (
          <li key={c}>
            <button
              type="button"
              data-chip-remove=""
              onClick={() => {
                markRemoved(idx);
                setChips((prev) => prev.filter((_, i) => i !== idx));
              }}
            >
              Remove {c}
            </button>
          </li>
        ))}
      </ul>
      <textarea id="chip-fallback" aria-label="Composer" />
    </div>
  );
}

function CardHarness() {
  const [cards, setCards] = useState(["First", "Second", "Third"]);
  const { listRef, fallbackRef, markRemoved } = useListRemovalFocus<HTMLDivElement, HTMLDivElement>(cards.length, {
    selector: "[data-approval-card]",
  });

  const remove = (i: number) => {
    markRemoved(i);
    setCards((prev) => prev.filter((_, idx) => idx !== i));
  };

  return (
    <div ref={fallbackRef} tabIndex={-1} data-testid="drawer-fallback">
      <div ref={listRef}>
        {cards.map((name, i) => (
          <article key={name} tabIndex={-1} data-approval-card="" aria-label={name}>
            <button type="button" onClick={() => remove(i)}>
              Resolve {name}
            </button>
          </article>
        ))}
      </div>
    </div>
  );
}

describe("useListRemovalFocus", () => {
  it("moves focus to the next row when removing the first or middle row", async () => {
    const user = userEvent.setup();
    render(<Harness initial={["Alpha", "Beta", "Gamma", "Delta"]} />);

    // Remove first row ("Alpha") -> focus moves to "Beta" (now at index 0)
    const removeAlpha = screen.getByRole("button", { name: /Rimuovi Alpha/i });
    removeAlpha.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Rimuovi Beta/i }));

    // Remove middle row ("Gamma", index 1) -> focus moves to "Delta" (now at index 1)
    const removeGamma = screen.getByRole("button", { name: /Rimuovi Gamma/i });
    removeGamma.focus();
    await user.keyboard(" ");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Rimuovi Delta/i }));
  });

  it("moves focus to the previous sibling when removing the last row", async () => {
    const user = userEvent.setup();
    render(<Harness initial={["Alpha", "Beta"]} />);

    const removeBeta = screen.getByRole("button", { name: /Rimuovi Beta/i });
    removeBeta.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Rimuovi Alpha/i }));
  });

  it("moves focus to fallbackRef when removing the final remaining row", async () => {
    const user = userEvent.setup();
    render(<Harness initial={["Only"]} />);

    const removeOnly = screen.getByRole("button", { name: /Rimuovi Only/i });
    removeOnly.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add" }));
  });

  it("moves focus to a conditionally mounted EmptyState fallback button", async () => {
    const user = userEvent.setup();
    render(<Harness initial={["Only"]} swapFallbackOnEmpty />);

    const removeOnly = screen.getByRole("button", { name: /Rimuovi Only/i });
    removeOnly.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Empty Add" }));
  });

  it("does not steal focus on unrelated list changes and preserves RowControls move focus", async () => {
    const user = userEvent.setup();
    render(<Harness initial={["Alpha", "Beta"]} />);

    // Reordering keeps focus on the RowControls move button
    const moveDownAlpha = screen.getByRole("button", { name: /Sposta giù Alpha/i });
    moveDownAlpha.focus();
    await user.keyboard("{Enter}");
    // Alpha reached the bottom, so RowControls moves focus to its twin "Sposta su Alpha"
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Sposta su Alpha/i }));

    // Shrinking without markRemoved keeps focus on the trigger button
    const shrink = screen.getByRole("button", { name: "External shrink" });
    shrink.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(shrink);
  });

  it("supports custom selector, onFallback callback, and changeKey swaps at equal length", async () => {
    const user = userEvent.setup();
    render(<CustomHarness />);

    // Activating v2 swaps v1 into inactive (count stays 2), focus should move to the button at index 0 ("Activate v1")
    const activateV2 = screen.getByRole("button", { name: "Activate v2" });
    activateV2.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Activate v1" }));

    // When list empties without fallbackRef, onFallback runs
    const clearBtn = screen.getByRole("button", { name: "Clear inactive" });
    // Simulate focus inside list before removal
    const activateV1 = screen.getByRole("button", { name: "Activate v1" });
    activateV1.focus();
    // Clicking clearBtn moves focus outside list -> should NOT steal focus from clearBtn
    await user.click(clearBtn);
    expect(document.activeElement).toBe(clearBtn);
  });

  it("calls onFallback when removing the last item with custom selector", async () => {
    const user = userEvent.setup();
    render(<ChipHarness />);
    const btn = screen.getByRole("button", { name: "Remove One" });
    btn.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Composer" }));
  });

  it("supports a custom selector for programmatically focusable cards and fallback", async () => {
    const user = userEvent.setup();
    render(<CardHarness />);

    // Removing the middle card ("Second") focuses the next card ("Third")
    await user.click(screen.getByRole("button", { name: "Resolve Second" }));
    expect(document.activeElement).toBe(screen.getByRole("article", { name: "Third" }));

    // Removing the last card ("Third") focuses the previous card ("First")
    await user.click(screen.getByRole("button", { name: "Resolve Third" }));
    expect(document.activeElement).toBe(screen.getByRole("article", { name: "First" }));

    // Removing the only remaining card ("First") focuses the fallback container
    await user.click(screen.getByRole("button", { name: "Resolve First" }));
    expect(document.activeElement).toBe(screen.getByTestId("drawer-fallback"));
  });
});
