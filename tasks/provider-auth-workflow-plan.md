# Plan: T3-style provider auth workflow

- [x] Add server-computed `selectable`, `blocked_reason`, `auth_source` to ProviderStatus
- [x] Add shared `ensure_provider_ready` preflight and enforce in chat/build/plan routes
- [x] Web: single working-provider predicate; thread pickers list only working providers
- [x] Settings: Providers surface with Connect → Verify → Ready flow and grouped states
- [x] Re-probe after in-thread secret answers; listen for provider changes
- [x] Tests: core selectable helper, server preflight rejection, AgentPicker/SettingsView
- [ ] Verify full suite + app refresh, merge to master

## Notes

- `ensure_provider_ready_in(registry, id)` is used by RunService so custom/test
  providers are validated against the registry that will run them.
- Legacy `claude` ids are canonicalized to `claude-code` at every entrypoint.
- Stored Settings keys count as credentials for `claude-code`, `codex`, and
  `opencode`; providers whose auth cannot be determined are shown as
  "Sign-in not confirmed" and never listed in threads.
- Plan mode keeps its offline fallback for unavailable providers; chat/build
  reject blocked providers before a worktree or process is created.
