import {
  type ChatMessage,
  CLOUD_BUDGET_NOTICE_MESSAGE,
  CLOUD_NOTICE_MESSAGE,
  PRIVACY_NOTICE_MESSAGE,
  RUN_ERROR_MESSAGE,
  type Session,
} from "../../../shared/api/types";

/** Stored system messages that hold UI notices as JSON: not part of the printed chat. */
const INTERNAL_MESSAGES = [
  RUN_ERROR_MESSAGE,
  CLOUD_NOTICE_MESSAGE,
  PRIVACY_NOTICE_MESSAGE,
  CLOUD_BUDGET_NOTICE_MESSAGE,
];

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function roleLabel(role: ChatMessage["role"]): string {
  switch (role) {
    case "user":
      return "User";
    case "assistant":
      return "Assistant";
    case "tool":
      return "Tool";
    case "system":
      return "System";
  }
}

/** Builds a clean, self-contained HTML document suitable for saving as PDF via the browser print dialog. */
export function buildPrintableChatHtml(session: Session, messages: ChatMessage[]): string {
  const visible = messages.filter((m) => !(m.role === "system" && INTERNAL_MESSAGES.includes(m.name ?? "")));
  const body = visible
    .map((m) => {
      const role = escapeHtml(roleLabel(m.role));
      const ts = m.created_at ? `<span class="ts">${escapeHtml(m.created_at)}</span>` : "";
      const reasoning = m.reasoning?.trim()
        ? `<div class="reasoning"><div class="label">Reasoning</div><pre>${escapeHtml(m.reasoning.trim())}</pre></div>`
        : "";
      const content = m.content.trim() ? `<div class="content">${escapeHtml(m.content.trim())}</div>` : "";
      const tools = m.tool_calls?.length
        ? m.tool_calls
            .map(
              (tc) =>
                `<div class="tool"><div class="label">Tool: ${escapeHtml(tc.name)}</div><pre>${escapeHtml(tc.arguments)}</pre></div>`,
            )
            .join("")
        : "";
      const atts = m.attachments?.length
        ? `<div class="atts">Attachments: ${m.attachments.map((a) => `${escapeHtml(a.name)} (${escapeHtml(a.mime)})`).join(", ")}</div>`
        : "";
      return `<article class="msg role-${escapeHtml(m.role)}"><header><strong>${role}</strong>${ts}</header>${reasoning}${content}${tools}${atts}</article>`;
    })
    .join("\n");

  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<title>${escapeHtml(session.title)}</title>
<style>
  :root { color-scheme: light; }
  body { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; color: #111827; max-width: 780px; margin: 24px auto; padding: 0 20px; line-height: 1.55; font-size: 14px; }
  h1 { font-size: 22px; margin: 0 0 6px; }
  .meta { color: #4b5563; font-size: 12px; margin: 0 0 20px; padding-bottom: 12px; border-bottom: 1px solid #e5e7eb; }
  .msg { margin: 0 0 16px; padding: 12px 14px; border: 1px solid #e5e7eb; border-radius: 8px; break-inside: avoid; }
  .role-user { background: #f9fafb; }
  .msg header { display: flex; justify-content: space-between; align-items: baseline; margin-bottom: 6px; font-size: 12px; }
  .ts { color: #6b7280; font-family: ui-monospace, SFMono-Regular, monospace; }
  .content { white-space: pre-wrap; word-break: break-word; }
  .reasoning, .tool { margin: 8px 0; padding: 8px 10px; background: #f3f4f6; border-radius: 6px; font-size: 12px; }
  .label { font-weight: 600; color: #374151; margin-bottom: 4px; }
  pre { margin: 0; white-space: pre-wrap; word-break: break-word; font-family: ui-monospace, SFMono-Regular, monospace; }
  .atts { margin-top: 8px; color: #4b5563; font-size: 12px; }
  @media print { body { margin: 0; max-width: none; } }
</style>
</head>
<body>
  <h1>${escapeHtml(session.title)}</h1>
  <div class="meta">Created: ${escapeHtml(session.created_at)} · Updated: ${escapeHtml(session.updated_at)}${session.topic ? ` · Topic: ${escapeHtml(session.topic)}` : ""}</div>
  ${body || "<p>No messages.</p>"}
</body>
</html>`;
}

/** Opens a clean print-to-PDF view for a conversation using a temporary print window or iframe fallback. */
export function printChatAsPdf(session: Session, messages: ChatMessage[]): void {
  const html = buildPrintableChatHtml(session, messages);
  const popup = typeof window !== "undefined" ? window.open("", "_blank", "noopener,noreferrer") : null;
  if (popup) {
    popup.document.open();
    popup.document.write(html);
    popup.document.close();
    popup.focus();
    popup.print();
    return;
  }
  const iframe = document.createElement("iframe");
  iframe.style.position = "fixed";
  iframe.style.right = "0";
  iframe.style.bottom = "0";
  iframe.style.width = "0";
  iframe.style.height = "0";
  iframe.style.border = "0";
  document.body.appendChild(iframe);
  const doc = iframe.contentDocument;
  if (doc) {
    doc.open();
    doc.write(html);
    doc.close();
    iframe.contentWindow?.focus();
    iframe.contentWindow?.print();
  }
  setTimeout(() => iframe.remove(), 1500);
}
