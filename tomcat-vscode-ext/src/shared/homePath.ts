// Host only. Rust also prefers an explicit HOME (including isolated test homes).
import * as os from "node:os";
import * as path from "node:path";

export function expandHomePath(value: string): string {
  const prefix = process.platform === "win32" ? /^(?:~(?:[\\/]|$)|\$HOME\/)/ : /^(?:~(?:\/|$)|\$HOME\/)/;
  const match = prefix.exec(value);
  if (!match) return value;
  return path.join(process.env.HOME || os.homedir(), value.slice(match[0].length));
}

/** A plan address is never relative to the workspace or extension host cwd. */
export function resolvePlanPath(value: string): string | undefined {
  const expanded = expandHomePath(value);
  if (!path.isAbsolute(expanded)) return undefined;
  return expanded;
}
