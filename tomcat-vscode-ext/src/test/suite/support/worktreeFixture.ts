import { execFile } from "node:child_process";
import { realpath, writeFile } from "node:fs/promises";
import * as path from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);
export const worktreeImage = "进度 100%.png";
const png = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAK0lEQVR4nA3JQREAAAyDsAqrsApDBLK2HxdiYuMiX6mtq7xldm7yN1gcwgElshfBr2E1gwAAAABJRU5ErkJggg==";

/** Only used with setupRealServeFixture's disposable workspace, before connecting the window. */
export async function createWorktreeFixture(cwd: string, env: NodeJS.ProcessEnv): Promise<string> {
  const git = (...args: string[]) => run("git", args, { cwd, env });
  await git("init", "-q");
  await writeFile(path.join(cwd, worktreeImage), Buffer.from(png, "base64"));
  await git("add", "--", worktreeImage);
  await git("-c", "user.name=Fixture", "-c", "user.email=test@example.org", "commit", "-qm", "fixture");
  const task = path.join(path.dirname(cwd), "worktree");
  await git("worktree", "add", "--detach", task);
  return realpath(task);
}

export async function removeWorktreeFixture(cwd: string, task: string, env: NodeJS.ProcessEnv): Promise<void> {
  await run("git", ["worktree", "remove", task], { cwd, env });
}
