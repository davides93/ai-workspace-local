import { render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { forceLocale } from "../i18n/locale";
import { PageSkeleton, SkeletonLines } from "./states";

afterEach(() => forceLocale("it"));

describe("loading skeletons live regions", () => {
  it("SkeletonLines exposes sr-only localized loading text inside role=status and keeps skeletons aria-hidden", () => {
    const { container } = render(<SkeletonLines lines={3} />);
    const status = screen.getByRole("status", { name: "Caricamento" });

    const srText = within(status).getByText("Caricamento");
    expect(srText).toHaveClass("sr-only");
    expect(srText).not.toHaveAttribute("aria-hidden", "true");

    const skeletons = container.querySelectorAll(".skeleton");
    expect(skeletons).toHaveLength(3);
    for (const sk of skeletons) {
      expect(sk).toHaveAttribute("aria-hidden", "true");
    }
  });

  it("PageSkeleton exposes sr-only localized loading text inside role=status and keeps skeletons aria-hidden", () => {
    forceLocale("en");
    const { container } = render(<PageSkeleton />);
    const status = screen.getByRole("status", { name: "Loading" });

    const srText = within(status).getByText("Loading");
    expect(srText).toHaveClass("sr-only");
    expect(srText).not.toHaveAttribute("aria-hidden", "true");

    const skeletons = container.querySelectorAll(".skeleton");
    expect(skeletons.length).toBeGreaterThan(0);
    for (const sk of skeletons) {
      expect(sk).toHaveAttribute("aria-hidden", "true");
    }
  });
});
