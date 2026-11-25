# Executing an assigned plan

Read the active plan’s dependency diagram. Do not split an ordinary Build at execution time. Finish and commit unassigned prerequisites first (shared contract and test-resource configuration); new worktrees start from that commit.

Dispatch one Worker per ready **name**, not per todo. Use `dispatch_agent` only for new Workers; there is no `id` argument. Continue an existing Worker with `resume_agent({id, prompt})`. Set `name` to the assigned name and `repo` to that group’s repository if different. Respect waves in the plan. Check that each ticket’s assigned IDs match the intended group before marking those items `in_progress`. An item-level error is not a ticket. Continue any independent parent work; if only Workers remain, end the turn rather than polling.

Apply the shared integration procedure as each report arrives. **After merging**, use one `update_plan` for that report: mark completed IDs with their individual evidence plus merge commit and `todosPath`. Missing or unfinished IDs remain in progress; resume their Worker when appropriate. The Worker’s private todos alone never complete the parent’s plan. Once all work todos are complete, start the final acceptance todo, load `verify`, and record combined verification before closing the plan.
