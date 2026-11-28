import { constants, promises as fs } from "node:fs";
import * as path from "node:path";

/** Environment override for this connection only; an existing user rg wins. */
export async function editorSearchPath(appRoot: string | undefined, env = process.env): Promise<NodeJS.ProcessEnv> {
  if (!appRoot || !path.isAbsolute(appRoot)) return {};
  const key = process.platform === "win32" ? Object.keys(env).find(k => k.toLowerCase() === "path") ?? "Path" : "PATH";
  for (const layout of ["node_modules/@vscode/ripgrep/bin", "node_modules.asar.unpacked/@vscode/ripgrep/bin",
    `node_modules.asar.unpacked/@vscode/ripgrep-universal/bin/${process.platform}-${process.arch}`]) {
    const dir = path.join(appRoot, layout);
    const rg = path.join(dir, process.platform === "win32" ? "rg.exe" : "rg");
    try {
      if (!(await fs.stat(rg)).isFile()) continue;
      await fs.access(rg, constants.X_OK);
    } catch { continue; }
    const current = env[key];
    return current?.split(path.delimiter).includes(dir) ? {} : { [key]: current ? current + path.delimiter + dir : dir };
  }
  return {};
}
