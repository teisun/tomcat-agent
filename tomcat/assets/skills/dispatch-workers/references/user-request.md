# Worker explicitly requested in chat

Clarify the target repository, goal, scope and acceptance commands before dispatch, asking only for material details not already supplied. Do not ask the Worker to make a user-owned decision. If relevant uncommitted source changes are needed, ask before committing them. For work spanning repositories, agree the interface and keep each Worker within one repository.

Dispatch the requested work. Reply with the actual Worker name, branch and what it will deliver, then **end this turn**. The user can chat or request another Worker while the first runs. Do not invent a plan, poll, or start extra Workers because more work could be parallelized.

On each report, follow the shared integration procedure and tell the user what landed or why it did not. If a Worker failed or stopped, ask whether to continue, replace it or take over rather than silently restarting it. When none are running and all reports have been handled, load `verify`, check the combined change, and tell the user the result and evidence.
