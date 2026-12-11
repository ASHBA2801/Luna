# Agent instructions

## Before exploring the workspace

1. **Read [agent log.md](agent%20log.md) by its known path first.** Your first workspace read after this file must be the log, before listing directories, searching, inspecting diffs, or opening other project files. Read the latest entries and any earlier ones relevant to the task. Each agent, including a delegated agent, follows this rule when it starts or resumes work and needs to explore files again.
2. Read the relevant section of [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) and the affected boundaries in [architecture.md](architecture.md). Use the log to find earlier decisions, changed files, tests, and unfinished work. Verify current behavior in the owning files before relying on a historical entry.
3. If the log is missing, recreate it at the same path before exploring further. State that earlier history is unavailable. If you cannot read it for another reason, report the specific access problem instead of treating the log as empty.

## Record every change

- Append an entry to the end of **agent log.md** for every coherent batch of workspace changes you make. Account for every file you create, edit, rename, or remove, including changes to this file and the architecture or plan. Record implementation, configuration, documentation, test, and generated-file changes when they are part of the work.
- Update the log as soon as the batch is complete and before handing work off or ending the turn. Record partial work and any failed, skipped, or pending verification. New agents must be able to tell what they can build on and where to continue.
- Include the date, task or phase, files changed, what changed and why, verification and actual outcome, and any open item. Use workspace-relative paths. Append a correction if an older entry needs clarification. The entry records its own append without a second log entry.
- Keep credentials, tokens, private account data, research content, and sensitive local paths out of the log. Read-only exploration alone does not require an entry.
- If multiple agents make changes, each records its own work. Preserve entries already appended by another agent and use an append operation for new entries.

## Keep the documents aligned

- Update **architecture.md** when implementation changes a component boundary, process relationship, durable state, privacy contract, memory policy, or provider integration.
- Update **IMPLEMENTATION_PLAN.md** when work changes a phase's scope, order, dependency, or exit gate. Keep planned verification distinct from checks that actually passed.
- Follow the request authorization, data isolation, and memory constraints in the architecture. Surface any unresolved design decision or failed gate in the log before handoff.
