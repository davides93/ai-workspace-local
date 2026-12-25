/**
 * The overlays with which a person answers or stops an agent stay out of the entry chunk, but are
 * fetched right after start: a tab left open across an update, or a network that drops later, must
 * not take them away. A failure here shows up again, with a notice, when the overlay is rendered.
 */
export function preloadSafetyOverlays() {
  void Promise.allSettled([
    import("../../features/approvals/components/ApprovalsBanner"),
    import("../../features/approvals/components/ApprovalDrawer"),
    import("../../features/ask/AskCenterBanner"),
    import("../../features/mcp/ElicitationDialog"),
    import("../../features/browser/ViewRequestOverlay"),
    import("./KillSwitchDialog"),
  ]);
}
