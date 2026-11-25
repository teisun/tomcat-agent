# When a parallel plan is worth writing

Compare **serial** (sum of the blocks) to **parallel** (shared prerequisites + longest block + separate setup/builds + serial integration). Choose parallel only for a clear wall-clock saving: at least two substantial independently verifiable blocks, stable interfaces, manageable file overlap. Small blocks, one dominant block, coupled edits or unclear savings: keep a normal plan. Do not assign names just to demonstrate parallelism.

For a worthwhile split:

1. Draw the waves. For each named group specify one target repo, file ownership, interface and focused acceptance command. Show dependencies and likely conflict hotspots in the body; no DAG metadata is needed.
2. Find shared test resources in the actual commands/config (ports, databases, caches, output paths). Add an unassigned prerequisite to make hardcoded settings configurable, write the source repo’s `.agents/worker.env`, and commit before dispatch. For example, `TEST_PORT=43${TOMCAT_WORKER_SLOT}` or `TEST_DB=app_test_${TOMCAT_WORKER_SLOT}`. If resources cannot be isolated, serialize those blocks. Never change the user's running shared service.
3. Set `worker` on each assigned work todo using the same name for the whole group (e.g. Jerry). Leave prerequisite, parent-owned work and final acceptance unassigned. In a revision use `update_plan` to change assignments, or an empty string to clear one. Re-check whether the plan is still faster as the decomposition changes. Do not create worktrees or dispatch while planning.
