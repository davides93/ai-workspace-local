# Harness 2 · proactive controls

Settings → Proactive assistant uses the current configuration layer and the existing engine tick. Choose Local only for device-only routing. Hybrid with confirmation changes chat routing to hybrid_ask but never enables cloud permissions. The proactive filter prefers local inference and can delegate to an eligible paired peer under engine policy. It does not silently select a public provider.

The engine handles quiet hours, interval, power, daily budget, proposal expiry and review. Pausing routines does not terminate an ongoing run. Use the existing emergency stop for that. DeviceAdapter remains a fake for integration testing.

The implementation adapts the interaction patterns in [OpenSkydive review](https://github.com/nafisfaysal/OpenSkydive/blob/HEAD/Sources/OpenSkydive/Safety.swift), [openSkydive private mode](https://github.com/ThinkFlowLab/openSkydive/blob/HEAD/docs/private-mode.md) and [AppuBot scheduled routines](https://github.com/sarthakguptadev/AppuBot/blob/HEAD/apps/desktop/src/main/core/services/routines.ts). No external agent software is installed. Window-level capture isolation, missed-run recovery across shutdowns and real device execution require separate implementation.

Open **Harness versions** in the proactive settings to import an agent configuration,
inspect snapshot files, save new manual snapshots, and activate a saved version.
The owner-only API checks `expected_active` before switching so concurrent updates
surface a conflict instead of overwriting silently. Activating a version immediately
updates the live prompt for agents bound to that harness (`own` mode replaces the
agent's `system_prompt` with the active version's `prompt.md`; `inherit` mode appends
the domain harness method to the agent's prompt), while unbound agents remain unchanged
and their harnesses act as archive-only snapshots.
