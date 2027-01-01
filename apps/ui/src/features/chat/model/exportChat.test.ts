import { expect, test } from "vitest";
import {
  type ChatMessage,
  CLOUD_BUDGET_NOTICE_MESSAGE,
  CLOUD_NOTICE_MESSAGE,
  PRIVACY_NOTICE_MESSAGE,
  RUN_ERROR_MESSAGE,
  type Session,
} from "../../../shared/api/types";
import { buildPrintableChatHtml } from "./exportChat";

const session = { id: "ses_1", title: "Chat", created_at: "2026-06-01", updated_at: "2026-06-01" } as Session;

test("the printable chat leaves out the stored run, cloud, cloud budget and privacy notices", () => {
  const notices = [RUN_ERROR_MESSAGE, CLOUD_NOTICE_MESSAGE, PRIVACY_NOTICE_MESSAGE, CLOUD_BUDGET_NOTICE_MESSAGE].map(
    (name, i): ChatMessage => ({
      id: `sys_${i}`,
      role: "system",
      name,
      content: `{"notice":"${name}"}`,
      created_at: "",
    }),
  );
  const html = buildPrintableChatHtml(session, [
    { id: "msg_1", role: "user", content: "Ciao", created_at: "" },
    ...notices,
  ]);
  expect(html).toContain("Ciao");
  expect(html).not.toContain("notice");
});
