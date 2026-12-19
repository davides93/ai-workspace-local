import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { type A2uiComponent, applyA2ui, normaliseComponents, type Obj, type SurfaceState } from "./protocol";
import { A2uiSurface } from "./Surface";

function makeSurface(surfaceId: string, components: A2uiComponent[], data: Obj = {}): SurfaceState {
  const s = applyA2ui(null, [
    { createSurface: { surfaceId } },
    { updateComponents: { surfaceId, components: normaliseComponents(components) } },
    { updateDataModel: { surfaceId, path: "/", value: data } },
  ]);
  if (!s) throw new Error("failed to build surface");
  return s;
}

describe("A2uiSurface accessibility", () => {
  describe("Tabs", () => {
    it("uses shared Tabs with aria-label, roving tabIndex, arrow/Home/End navigation, and surface-scoped aria-controls/aria-labelledby", async () => {
      const user = userEvent.setup();
      const surface = makeSurface("surf1", [
        {
          id: "root",
          component: "Tabs",
          tabs: [
            { title: "Overview", child: "p0" },
            { title: "Details", child: "p1" },
            { title: "Logs", child: "p2" },
          ],
        },
        { id: "p0", component: "Text", text: "Overview body" },
        { id: "p1", component: "Text", text: "Details body" },
        { id: "p2", component: "Text", text: "Logs body" },
      ]);

      render(<A2uiSurface surface={surface} onAction={vi.fn()} />);

      const tablist = screen.getByRole("tablist");
      expect(tablist.getAttribute("aria-label")?.trim()).toBeTruthy();

      const tabs = within(tablist).getAllByRole("tab");
      expect(tabs).toHaveLength(3);
      expect(tabs[0]).toHaveAttribute("aria-selected", "true");
      expect(tabs[0]).toHaveAttribute("tabindex", "0");
      expect(tabs[1]).toHaveAttribute("aria-selected", "false");
      expect(tabs[1]).toHaveAttribute("tabindex", "-1");
      expect(tabs[2]).toHaveAttribute("aria-selected", "false");
      expect(tabs[2]).toHaveAttribute("tabindex", "-1");

      // Surface-scoped IDs link tab <-> tabpanel
      expect(tabs[0].id).toContain("a2ui-surf1-root");
      const panel0 = screen.getByRole("tabpanel");
      expect(panel0).toHaveAttribute("id", tabs[0].getAttribute("aria-controls"));
      expect(panel0).toHaveAttribute("aria-labelledby", tabs[0].id);
      expect(panel0).toHaveTextContent("Overview body");

      // Keyboard navigation: ArrowRight, End, ArrowLeft, Home
      tabs[0].focus();
      await user.keyboard("{ArrowRight}");
      expect(tabs[1]).toHaveFocus();
      expect(tabs[1]).toHaveAttribute("aria-selected", "true");
      expect(tabs[1]).toHaveAttribute("tabindex", "0");
      expect(tabs[0]).toHaveAttribute("tabindex", "-1");
      const panel1 = screen.getByRole("tabpanel");
      expect(panel1).toHaveAttribute("id", tabs[1].getAttribute("aria-controls"));
      expect(panel1).toHaveAttribute("aria-labelledby", tabs[1].id);
      expect(panel1).toHaveTextContent("Details body");

      await user.keyboard("{End}");
      expect(tabs[2]).toHaveFocus();
      expect(tabs[2]).toHaveAttribute("aria-selected", "true");
      expect(screen.getByRole("tabpanel")).toHaveTextContent("Logs body");

      await user.keyboard("{ArrowLeft}");
      expect(tabs[1]).toHaveFocus();
      expect(tabs[1]).toHaveAttribute("aria-selected", "true");

      await user.keyboard("{Home}");
      expect(tabs[0]).toHaveFocus();
      expect(tabs[0]).toHaveAttribute("aria-selected", "true");
      expect(screen.getByRole("tabpanel")).toHaveTextContent("Overview body");
    });
  });

  describe("Modal triggers and focus restoration", () => {
    it.each([
      {
        name: "Text",
        trigger: { id: "trig", component: "Text", text: "Open text modal" } as A2uiComponent,
        extra: [] as A2uiComponent[],
        accessibleName: /Open text modal/i,
      },
      {
        name: "Card",
        trigger: { id: "trig", component: "Card", child: "cardText" } as A2uiComponent,
        extra: [{ id: "cardText", component: "Text", text: "Preview card" }] as A2uiComponent[],
        accessibleName: /Preview card/i,
      },
      {
        name: "Image",
        trigger: {
          id: "trig",
          component: "Image",
          url: "data:image/gif;base64,R0lGODlhAQABAAAAACw=",
          description: "Chart thumbnail",
        } as A2uiComponent,
        extra: [] as A2uiComponent[],
        accessibleName: /Chart thumbnail/i,
      },
      {
        name: "Icon",
        trigger: { id: "trig", component: "Icon", name: "info" } as A2uiComponent,
        extra: [] as A2uiComponent[],
        accessibleName: /info/i,
      },
    ])(
      "wraps non-Button $name trigger in a native button, opens with Enter/Space, and restores focus on Escape",
      async ({ trigger, extra, accessibleName }) => {
        const user = userEvent.setup();
        const surface = makeSurface("modal-non-btn", [
          { id: "root", component: "Modal", trigger: "trig", content: "body" },
          trigger,
          ...extra,
          { id: "body", component: "Text", text: "Modal content" },
        ]);

        render(<A2uiSurface surface={surface} onAction={vi.fn()} />);

        const triggerButton = screen.getByRole("button", { name: accessibleName });
        expect(triggerButton.tagName).toBe("BUTTON");
        expect(triggerButton).toHaveAttribute("type", "button");
        expect(triggerButton.querySelector("button")).toBeNull();

        // Open with Enter
        triggerButton.focus();
        expect(triggerButton).toHaveFocus();
        await user.keyboard("{Enter}");
        const dialog = screen.getByRole("dialog");
        expect(dialog).toHaveAttribute("aria-modal", "true");
        expect(within(dialog).getByText("Modal content")).toBeInTheDocument();

        // Close with Escape and restore focus to trigger
        await user.keyboard("{Escape}");
        expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
        expect(triggerButton).toHaveFocus();

        // Open with Space
        await user.keyboard(" ");
        expect(screen.getByRole("dialog")).toBeInTheDocument();

        // Close with Escape again
        await user.keyboard("{Escape}");
        expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
        expect(triggerButton).toHaveFocus();
      },
    );

    it("keeps direct Button triggers unwrapped (no nested buttons) and restores focus on Escape", async () => {
      const user = userEvent.setup();
      const onAction = vi.fn();
      const surface = makeSurface("modal-btn", [
        { id: "root", component: "Modal", trigger: "trig", content: "body" },
        { id: "trig", component: "Button", child: "trigLabel" },
        { id: "trigLabel", component: "Text", text: "Open details" },
        { id: "body", component: "Text", text: "Dialog details" },
      ]);

      const { container } = render(<A2uiSurface surface={surface} onAction={onAction} />);

      const buttons = screen.getAllByRole("button", { name: /Open details/i });
      expect(buttons).toHaveLength(1);
      const triggerButton = buttons[0];
      expect(triggerButton.tagName).toBe("BUTTON");
      expect(triggerButton.querySelector("button")).toBeNull();
      expect(triggerButton.parentElement?.closest("button")).toBeNull();
      expect(container.querySelectorAll("button")).toHaveLength(1);

      triggerButton.focus();
      await user.keyboard("{Enter}");
      expect(screen.getByRole("dialog")).toBeInTheDocument();
      expect(onAction).not.toHaveBeenCalled();

      await user.keyboard("{Escape}");
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
      expect(triggerButton).toHaveFocus();
    });
  });

  describe("Form validation error association", () => {
    it("wires TextField (shortText and longText) via shared Field with aria-invalid, aria-describedby, and a single role=alert", async () => {
      const user = userEvent.setup();
      const surface = makeSurface(
        "form-text",
        [
          { id: "root", component: "Column", children: ["email", "notes"] },
          {
            id: "email",
            component: "TextField",
            label: "Email",
            value: { path: "/email" },
            checks: [
              { condition: { call: "required", args: { value: { path: "/email" } } }, message: "Email is required" },
              { condition: { call: "email", args: { value: { path: "/email" } } }, message: "Must be a valid email" },
            ],
          },
          {
            id: "notes",
            component: "TextField",
            variant: "longText",
            label: "Notes",
            value: { path: "/notes" },
            checks: [
              { condition: { call: "required", args: { value: { path: "/notes" } } }, message: "Notes required" },
            ],
          },
        ],
        { email: "", notes: "" },
      );

      render(<A2uiSurface surface={surface} onAction={vi.fn()} />);

      const emailInput = screen.getByLabelText("Email");
      const notesInput = screen.getByLabelText("Notes");
      expect(emailInput).not.toHaveAttribute("aria-invalid");
      expect(emailInput).not.toHaveAttribute("aria-describedby");

      // Focus and blur email -> triggers both checks in a single role="alert"
      await user.click(emailInput);
      await user.tab();

      const alerts = screen.getAllByRole("alert");
      expect(alerts).toHaveLength(1);
      expect(alerts[0]).toHaveAttribute("id", "a2ui-form-text-email-error");
      expect(alerts[0]).toHaveTextContent("Email is required");
      expect(alerts[0]).toHaveTextContent("Must be a valid email");
      expect(emailInput).toHaveAttribute("aria-invalid", "true");
      expect(emailInput).toHaveAttribute("aria-describedby", "a2ui-form-text-email-error");

      // Fix email -> email alert clears (returning focus to email also blurs notes, triggering its error)
      await user.type(emailInput, "ada@example.com");
      expect(emailInput).not.toHaveAttribute("aria-invalid");
      expect(emailInput).not.toHaveAttribute("aria-describedby");
      expect(document.getElementById("a2ui-form-text-email-error")).toBeNull();

      // LongText textarea alert is linked via aria-describedby and aria-invalid
      const notesAlert = screen.getByRole("alert");
      expect(notesAlert).toHaveAttribute("id", "a2ui-form-text-notes-error");
      expect(notesAlert).toHaveTextContent("Notes required");
      expect(notesInput).toHaveAttribute("aria-invalid", "true");
      expect(notesInput).toHaveAttribute("aria-describedby", "a2ui-form-text-notes-error");
    });

    it("wires DateTimeInput via shared Field with aria-invalid, aria-describedby, and role=alert", async () => {
      const user = userEvent.setup();
      const surface = makeSurface(
        "form-date",
        [
          {
            id: "root",
            component: "DateTimeInput",
            label: "Due date",
            value: { path: "/due" },
            checks: [
              { condition: { call: "required", args: { value: { path: "/due" } } }, message: "Due date is required" },
            ],
          },
        ],
        { due: "" },
      );

      render(<A2uiSurface surface={surface} onAction={vi.fn()} />);

      const input = screen.getByLabelText("Due date");
      expect(input).not.toHaveAttribute("aria-invalid");
      await user.click(input);
      await user.tab();

      const alert = screen.getByRole("alert");
      expect(alert).toHaveAttribute("id", "a2ui-form-date-root-error");
      expect(alert).toHaveTextContent("Due date is required");
      expect(input).toHaveAttribute("aria-invalid", "true");
      expect(input).toHaveAttribute("aria-describedby", "a2ui-form-date-root-error");
    });

    it("wires CheckBox with deterministic role=alert error, aria-invalid, and aria-describedby", async () => {
      const user = userEvent.setup();
      const surface = makeSurface(
        "form-check",
        [
          {
            id: "root",
            component: "CheckBox",
            label: "Accept terms",
            value: { path: "/agree" },
            checks: [{ condition: { path: "/agree" }, message: "You must accept the terms" }],
          },
        ],
        { agree: false },
      );

      render(<A2uiSurface surface={surface} onAction={vi.fn()} />);

      const checkbox = screen.getByRole("checkbox", { name: "Accept terms" });
      expect(checkbox).not.toHaveAttribute("aria-invalid");
      expect(checkbox).not.toHaveAttribute("aria-describedby");

      // Check then uncheck -> touched and invalid
      await user.click(checkbox);
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      await user.click(checkbox);

      const alert = screen.getByRole("alert");
      expect(alert).toHaveAttribute("id", "a2ui-form-check-root-error");
      expect(alert).toHaveTextContent("You must accept the terms");
      expect(checkbox).toHaveAttribute("aria-invalid", "true");
      expect(checkbox).toHaveAttribute("aria-describedby", "a2ui-form-check-root-error");
      // Error is not nested inside the checkbox label
      expect(checkbox.closest("label")?.contains(alert)).toBe(false);
    });

    it("wires ChoicePicker fieldset with deterministic role=alert error, aria-invalid, and aria-describedby", async () => {
      const user = userEvent.setup();
      const surface = makeSurface(
        "form-choice",
        [
          {
            id: "root",
            component: "ChoicePicker",
            variant: "multipleSelection",
            label: "Topics",
            value: { path: "/topics" },
            options: [
              { label: "Design", value: "design" },
              { label: "Engineering", value: "eng" },
            ],
            checks: [
              {
                condition: { call: "required", args: { value: { path: "/topics" } } },
                message: "Select at least one topic",
              },
            ],
          },
        ],
        { topics: [] },
      );

      render(<A2uiSurface surface={surface} onAction={vi.fn()} />);

      const fieldset = screen.getByRole("group", { name: "Topics" });
      expect(fieldset).not.toHaveAttribute("aria-invalid");
      expect(fieldset).not.toHaveAttribute("aria-describedby");

      const designBox = screen.getByRole("checkbox", { name: "Design" });
      // Select then deselect -> touched and invalid
      await user.click(designBox);
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      await user.click(designBox);

      const alert = screen.getByRole("alert");
      expect(alert).toHaveAttribute("id", "a2ui-form-choice-root-error");
      expect(alert).toHaveTextContent("Select at least one topic");
      expect(fieldset).toHaveAttribute("aria-invalid", "true");
      expect(fieldset).toHaveAttribute("aria-describedby", "a2ui-form-choice-root-error");
    });
  });
});
