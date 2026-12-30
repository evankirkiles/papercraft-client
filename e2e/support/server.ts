import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { copyFile, mkdtemp, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";

const FIXTURES = path.resolve(import.meta.dirname, "../../tests/fixtures");

/** A document from `tests/fixtures`. */
export type Fixture = "cube" | "cube-cut";

export interface DocumentServer {
  url: string;
  /**
   * Adds a copy of a fixture under an id of its own, and returns the id. The
   * server keeps documents in memory, so sharing one would leak edits between
   * tests.
   */
  addDocument(fixture: Fixture): Promise<string>;
  /** Adds a copy of a `.glb` from anywhere on disk. */
  addFile(file: string): Promise<string>;
  stop(): Promise<void>;
}

export async function startServer(): Promise<DocumentServer> {
  const documents = await mkdtemp(path.join(os.tmpdir(), "paperarium-e2e-"));
  const binary = process.env.PP_SERVER_BIN;
  if (!binary) throw new Error("globalSetup didn't build the server");
  const child = spawn(binary, {
    env: { ...process.env, PP_ADDR: "127.0.0.1:0", PP_DOCUMENTS: documents },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const exited = new Promise<void>((resolve) =>
    child.on("exit", () => resolve())
  );

  const address = await new Promise<string>((resolve, reject) => {
    let output = "";
    child.on("error", reject);
    child.on("exit", (code) =>
      reject(new Error(`The server exited with ${code}:\n${output}`))
    );
    child.stdout.on("data", (chunk) => {
      output += chunk;
      const match = output.match(/^listening on (\S+)$/m);
      if (match) resolve(match[1]);
    });
  });

  const addFile = async (file: string) => {
    const id = randomUUID();
    await copyFile(file, path.join(documents, `${id}.glb`));
    return id;
  };

  return {
    url: `ws://${address}`,
    addFile,
    addDocument: (fixture) => addFile(path.join(FIXTURES, `${fixture}.glb`)),
    async stop() {
      child.kill();
      await exited;
      await rm(documents, { recursive: true });
    },
  };
}
