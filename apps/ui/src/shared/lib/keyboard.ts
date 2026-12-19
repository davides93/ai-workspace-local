export interface TypingTargetLike {
  tagName?: string;
  type?: string;
  isContentEditable?: boolean;
}

const NON_TEXT_INPUT_TYPES = new Set(["radio", "checkbox", "button", "submit", "reset"]);

/** True when a keyboard event target is an editable field where typing should not trigger shortcuts. */
export function isTypingTarget(target: EventTarget | TypingTargetLike | null | undefined): boolean {
  if (!target) return false;
  const el = target as TypingTargetLike;
  if (el.isContentEditable) return true;
  const tag = (el.tagName ?? "").toUpperCase();
  if (tag === "TEXTAREA" || tag === "SELECT") return true;
  return tag === "INPUT" && !NON_TEXT_INPUT_TYPES.has((el.type ?? "text").toLowerCase());
}
