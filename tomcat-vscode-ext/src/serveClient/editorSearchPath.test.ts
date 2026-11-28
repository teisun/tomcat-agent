import { promises as fs } from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { it, expect } from "vitest";
import { editorSearchPath } from "./editorSearchPath";

it("adds the editor's executable last without changing the controller environment", async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), "editor-rg-"));
  try {
    const env = { PATH: path.join(root, "user-bin") };
    expect(await editorSearchPath(root, env)).toEqual({});
    for (const layout of [`node_modules.asar.unpacked/@vscode/ripgrep-universal/bin/${process.platform}-${process.arch}`, "node_modules/@vscode/ripgrep/bin"]) {
      const dir = path.join(root, layout);
      await fs.mkdir(dir, { recursive: true });
      await fs.writeFile(path.join(dir, process.platform === "win32" ? "rg.exe" : "rg"), "", { mode: 0o700 });
      expect(await editorSearchPath(root, env)).toEqual({ PATH: env.PATH + path.delimiter + dir });
    }
    expect(env.PATH).toBe(path.join(root, "user-bin"));
  } finally { await fs.rm(root, { recursive: true, force: true }); }
});
