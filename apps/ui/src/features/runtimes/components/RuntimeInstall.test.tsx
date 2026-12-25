import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { InstallJob } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { InstallProgress } from "./RuntimeInstall";

const makeJob = (overrides: Partial<InstallJob> = {}): InstallJob => ({
  runtime_id: "ollama",
  state: "running",
  step: 1,
  steps: 3,
  log: ["Downloading package..."],
  ...overrides,
});

describe("InstallProgress", () => {
  it("scopes polite announcements to LiveStatus and omits aria-live on the outer container", () => {
    const { container, rerender } = render(<InstallProgress job={makeJob()} />);

    const outer = container.firstElementChild as HTMLElement;
    expect(outer).toHaveClass("stack");
    expect(outer).not.toHaveAttribute("aria-live");

    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");
    expect(status).not.toHaveClass("sr-only");
    expect(status).toHaveClass("text-sm");
    expect(status).toHaveTextContent(t("runtimes.installazione_in_corso_passo_di", { step: 1, steps: 3 }));

    // Appending log lines during the same step must not change the LiveStatus text.
    rerender(<InstallProgress job={makeJob({ log: ["Downloading package...", "25% complete", "50% complete"] })} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(status).toHaveTextContent(t("runtimes.installazione_in_corso_passo_di", { step: 1, steps: 3 }));

    // Advancing to the next step updates the concise status message.
    rerender(<InstallProgress job={makeJob({ step: 2, log: ["Extracting archive..."] })} />);
    expect(status).toHaveTextContent(t("runtimes.installazione_in_corso_passo_di", { step: 2, steps: 3 }));

    // Terminal completion state updates the concise status message.
    rerender(<InstallProgress job={makeJob({ state: "done", step: 3, log: ["Done."] })} />);
    expect(status).toHaveTextContent(t("runtimes.installazione_completata_il_runtime_e"));
  });

  it("silences streaming log output with aria-live='off' while preserving accessibility attributes", () => {
    const { rerender } = render(<InstallProgress job={makeJob({ log: ["line 1"] })} />);

    const log = screen.getByRole("log", { name: t("runtimes.output_dell_installazione") });
    expect(log.tagName).toBe("PRE");
    expect(log).toHaveAttribute("aria-live", "off");
    expect(log).toHaveAttribute("tabindex", "0");
    expect(log.closest('[aria-live="polite"]')).toBeNull();
    expect(log).toHaveTextContent("line 1");

    Object.defineProperty(log, "scrollHeight", { configurable: true, value: 420 });
    rerender(<InstallProgress job={makeJob({ log: ["line 1", "line 2"] })} />);
    expect(log.textContent).toBe("line 1\nline 2");
    expect(log.scrollTop).toBe(420);
  });

  it("renders job.error with role='alert' outside the polite status region", () => {
    render(
      <InstallProgress
        job={makeJob({
          state: "failed",
          step: 2,
          error: "Checksum mismatch",
          log: ["Downloading...", "Checksum mismatch"],
        })}
      />,
    );

    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(t("runtimes.installazione_non_riuscita"));

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Checksum mismatch");
    expect(status.contains(alert)).toBe(false);
    expect(alert.closest('[aria-live="polite"]')).toBeNull();
  });
});
