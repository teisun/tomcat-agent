# When a parallel plan is worth writing

Compare **serial** (sum of the blocks) to **parallel** (shared prerequisites + longest block + separate setup/builds + serial integration). Choose parallel only for a clear wall-clock saving: at least two substantial independently verifiable blocks, stable interfaces, manageable file overlap. Small blocks, one dominant block, coupled edits or unclear savings: keep a normal plan. Do not assign names just to demonstrate parallelism.

For a worthwhile split:

1. Draw the waves. For each named group specify one target repo, file ownership, interface and focused acceptance command. Show dependencies and likely conflict hotspots in the body; no DAG metadata is needed.
2. Find shared test resources in the actual commands/config (ports, databases, caches, output paths). Put the actual handoff in the unassigned prerequisite todo, not just in the design prose: say which test launcher will read which environment variable and that the parent will commit the source repo’s `.agents/worker.env` before dispatch. A todo that only says “isolate resources” leaves the executor guessing. Slots are integers 1 through 16 (not zero-based or zero-padded). For example, `TEST_PORT=$((3000 + TOMCAT_WORKER_SLOT * 10))` or `TEST_DB=app_test_${TOMCAT_WORKER_SLOT}`. If resources cannot be isolated, serialize those blocks. Never change the user's running shared service.
3. Set `worker` on each assigned work todo using the same name for the whole group (e.g. Jerry). Leave prerequisite, parent-owned work and final acceptance unassigned. In a revision use `update_plan` to change assignments, or an empty string to clear one. Re-check whether the plan is still faster as the decomposition changes. Do not create worktrees or dispatch while planning.
