# Parallel plan

Each worker group is one compilation unit that passed the gate; everything else stays with the parent.

1. Draw the waves. For each group specify the target repo, file ownership, interface and focused acceptance command. Put blocking contracts in an unassigned prerequisite todo. Show dependencies and likely conflict hotspots in the body; no DAG metadata is needed.
2. Run integration tests in the parent after merging.
3. Set `worker` on each assigned work todo, using the same name for the whole group (e.g. Jerry). Leave the prerequisite, parent-owned work and final acceptance unassigned. Integrate one checked report at a time as it arrives; do not prescribe an order or wait for all reports. In a revision use `update_plan` to change assignments, or an empty string to clear one. Do not create worktrees or dispatch while planning.
