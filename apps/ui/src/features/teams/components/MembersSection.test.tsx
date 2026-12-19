import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { TeamDef } from "../../../shared/api/types";
import type { AgentOption, TeamIssue } from "../model/teams";
import { MembersSection } from "./MembersSection";

function StatefulMembers({ initial }: { initial: TeamDef }) {
  const [team, setTeam] = useState(initial);
  return (
    <MembersSection team={team} options={options} issues={[]} onChange={(p) => setTeam((t) => ({ ...t, ...p }))} />
  );
}

const options: AgentOption[] = [
  { id: "a1", name: "Planner", remote: false },
  { id: "a2", name: "Coder", remote: false },
];

const baseTeam = (patch: Partial<TeamDef> = {}): TeamDef => ({
  id: "t1",
  name: "Team 1",
  description: "",
  strategy: "supervisor",
  members: [],
  ...patch,
});

describe("MembersSection ARIA associations", () => {
  it("inherits FieldContext on AgentSelect for supervisor and associates membersError and hint on tm-add", () => {
    const issues: TeamIssue[] = [
      { field: "supervisor", level: "error", message: "Scegli un supervisore" },
      { field: "members", level: "error", message: "Aggiungi almeno un membro" },
    ];
    render(<MembersSection team={baseTeam()} options={options} issues={issues} onChange={vi.fn()} />);

    const supervisor = document.getElementById("tm-supervisor")!;
    const supervisorErr = screen.getByText("Scegli un supervisore");
    expect(supervisor).toHaveAttribute("aria-invalid", "true");
    expect((supervisor.getAttribute("aria-describedby") ?? "").split(" ")[0]).toBe(supervisorErr.id);

    const add = document.getElementById("tm-add")!;
    const membersErr = screen.getByText("Aggiungi almeno un membro");
    expect(membersErr.id).toBe("tm-members-error");
    expect(add).toHaveAttribute("aria-invalid", "true");
    expect(add).toHaveAttribute("aria-describedby", "tm-members-error tm-members-hint");
  });

  it("links only tm-members-hint on tm-add when there is no members error, and inherits FieldContext on aggregator", () => {
    const issues: TeamIssue[] = [{ field: "aggregator", level: "error", message: "Aggregatore non valido" }];
    render(
      <MembersSection team={baseTeam({ strategy: "parallel" })} options={options} issues={issues} onChange={vi.fn()} />,
    );

    const add = document.getElementById("tm-add")!;
    expect(add).not.toHaveAttribute("aria-invalid");
    expect(add).toHaveAttribute("aria-describedby", "tm-members-hint");

    const aggregator = document.getElementById("tm-aggregator")!;
    const aggErr = screen.getByText("Aggregatore non valido");
    expect(aggregator).toHaveAttribute("aria-invalid", "true");
    expect((aggregator.getAttribute("aria-describedby") ?? "").split(" ")[0]).toBe(aggErr.id);
  });

  it("restores focus to adjacent member remove button and then to #tm-add select when removing members via keyboard", async () => {
    const user = userEvent.setup();
    render(
      <StatefulMembers
        initial={baseTeam({
          members: [
            { agent: "a1", role: "plan" },
            { agent: "a2", role: "code" },
          ],
        })}
      />,
    );

    const removeFirst = screen.getByRole("button", { name: /Rimuovi il membro Planner/i });
    removeFirst.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Rimuovi il membro Coder/i }));

    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(document.getElementById("tm-add"));
  });
});
