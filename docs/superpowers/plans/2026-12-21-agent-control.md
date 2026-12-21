# Control agents and automate Witty locally

Follow the [phase scope and checks](../specs/2026-12-21-agent-features-design.md) throughout.

Read #136, #19, [the draft control design](../specs/2026-12-08-agent-control-design.md), proposed
[ADR-0022](../../adr/0022-agent-control-api.md) and [ADR-0019](../../adr/0019-agent-adapters-and-consent.md).

## 1. Settle the contract before implementation

- [ ] Reconcile draft assumptions with `witty-agents/tests/parity`, the profile resolver and current
      client/server startup. Check supported client versions, prompt arguments, last-answer sources,
      per-process configuration and MCP revisions in current primary documentation. Use synthetic
      sessions. Preserve the agreed handwritten stdio approach, profile opt-in, optional confirmation
      and defaults of 12 live children and depth 12 from the draft.
- [ ] Obtain the owner's ruling on the draft and proposed ADR. Compare server-held profile snapshots
      with asking the attached window to resolve launches. The first risks stale permission settings,
      the second depends on a responsive window. Recommend revalidating the selected profile at launch
      and refusing when current approval cannot be established. Resolve disconnected behavior,
      parent exit, caller attribution across upgrades, result visibility, waits and cancellation.
      Agree on confirmation and Overview mockups. Keep user control of permission questions absolute.
- [ ] Define separate operations available to a local CLI user and a calling agent. Do not expose a
      general action, raw input, arbitrary launch flags or a way to approve dialogs through agent tools.
      Document the same-user limit on per-terminal attribution. Address how the general CLI interacts
      with that limit before enabling automation.

## 2. Launch and observe a child

- [ ] Add prompt and result capabilities through the adapter contract. Use `profile_launch_gets_hook_settings`
      in `witty-server/tests/agents/main.rs` and `codex_replays_the_named_rollout_and_follows_appends`
      and `detects_claude_by_process_and_streams_transcript` in `witty-agents/tests/host`. Check a prompt
      beginning with a flag, multiline Unicode, oversize input, a missing adapter, incomplete records,
      an interleaved subagent and a second conversation in the same folder. Unsupported results return
      status only. A prompt is passed at launch, never typed into a running terminal.
- [ ] Implement the scoped server operations for spawn, list, status, wait, result and stop. Use
      `terminal_env_has_id_and_hook_socket` and `activity_output_only_for_owned_terminals` in
      `tests/agents/main.rs`. Check invalid and expired callers, unrelated children, a moved tab,
      concurrent requests at both caps, failed launch rollback, repeated stop, timeout, cancellation
      and a lost caller. Bound queues and response sizes. Keep a wait off the router loop.
- [ ] Exercise a child tab and split, visible ancestry, attention, closing a parent with children and
      Recently closed. Use `a_question_a_lost_window_left_open_is_asked_again` in `tests/agents/consent.rs`
      and `subscribed_window_sees_every_workspace` in `tests/overview.rs`. Refusal, stale confirmation
      and window loss never launch a child. Verify independent children remain reachable by the user.

## 3. Expose the approved interfaces

- [ ] Connect `witty-server mcp` to the operations. Cover initialization, negotiation, ping, tool
      schemas showing profile permissions, calls, errors, cancellation, malformed and oversized input,
      EOF and clean stdout. Outside an attributed terminal expose no tools. Test per-launch setup and
      consent before any global integration using `consent_add_needs_a_pending_question` in
      `witty-agents/tests/host/consent.rs`. Verify with Claude Code and Codex under isolated settings.
- [ ] For #19 review the CLI syntax, target IDs, allowed actions, JSON event schema, exit codes and
      compatibility. Implement run, act and event streaming, then the agent commands over the same
      operations. Keep existing window launches intact. Use `parses_profile` in
      `apps/client/src/args/tests.rs` and `sync_returns_after_everything_sent_before_it_was_handled` in
      `witty-server/tests/harness.rs`. Test an ambiguous target, broken pipe, version mismatch, slow
      subscriber, reconnect and command completion racing subscription. Keep private prompts and
      results out of general event streams and logs.
- [ ] Run adapter, protocol, server, app and UI tests. Demonstrate cross-vendor launch, wait, status,
      result and stop in both directions with a user-visible approval request. Verify the corresponding
      CLI operations. Document supported combinations and limits. Reconcile #19 and #136 separately,
      retaining #136's later ideas and #137 remote clients outside this delivery.
