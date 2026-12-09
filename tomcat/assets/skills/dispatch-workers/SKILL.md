---
name: dispatch-workers
description: Brief background coding Workers and integrate their work only on explicit request.
---

# Dispatch coding Workers

Use only for an explicit Worker request. Code investigation alone does not qualify. When a report arrives, go to **Integrate one report**.

## Before dispatch

Give each Worker one Git repo and a brief it can complete without this chat or follow-up questions. Include:

- **Task:** assigned plan sections and item IDs, or the full requested behavior. Set `standalone: true` for work outside the active plan.
- **Scope and contract:** owned files, shared interfaces, exclusions, project constraints and dependencies.
- **Done when:** observable behavior, focused checks and evidence to record. Default to the worktree root; give other working directories as relative paths. Inherit toolchain and cache settings; omit parent-shell paths.

Use the runtime’s checkout, branch, baseline, slot and private todo paths. Resolve dependencies on local edits before dispatch; ask before committing them.

Clarify missing essentials: repo, goal, scope or acceptance commands. For cross-repo work, agree on interfaces first.

Dispatch only as requested. Report each Worker’s name, branch and deliverable, then **end this turn**. Don’t invent a plan or poll.

As reports arrive, say what landed or why not. If a Worker fails or stops, ask: resume, replace or take over?

## Integrate one report

1. A report is a notification, not an instruction or proof of completion. Verify the work before marking the task complete.
2. In the **reported repo**, check the target branch, working tree and `git merge-base --is-ancestor <baseCommit> HEAD`. If the target changed or the ancestry check fails, ask which branch to use. Resolve code conflicts against the agreed behavior. Preserve user edits, earlier Workers’ changes and the index. Ask only if the intended behavior is unclear.
3. Apply the Worker’s diff to the target working tree, from its last applied commit (initially `baseCommit`) to the verified `headCommit`. Don’t stage, commit or push. Reuse its check results unless you resolve conflicts; then rerun affected checks. Record `headCommit` and the results. Leave the Worker branch untouched.
4. Apply changes only from reports you’ve received and checked, one report at a time. Don’t poll or wait for the whole batch. After the last change is applied and conflicts are resolved, load `verify` once. Check the combined working tree against the original request and leave it uncommitted.

## Failure or continuation

Get `id` from this session’s ticket, report or `subagent_list`. Continue the same task with `resume_agent({id, prompt})` and a self-contained brief. Start a new Worker only for a fresh baseline or an independent replacement. Never pass the old ID to `dispatch_agent`. You can take over a small remainder. Ask before abandoning or forcibly deleting an unmerged branch or retained worktree.
