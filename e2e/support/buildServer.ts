import { execFileSync } from "node:child_process";
import path from "node:path";

const SERVER_CRATE = path.resolve(
  import.meta.dirname,
  "../../crates/pp_server"
);

/** Builds the document server once, for each worker to run a copy of. */
export default function buildServer() {
  const output = execFileSync(
    "cargo",
    ["build", "--example", "local", "--message-format=json"],
    {
      cwd: SERVER_CRATE,
      encoding: "utf8",
      maxBuffer: 1 << 28,
      stdio: ["ignore", "pipe", "inherit"],
    }
  );
  const executable = output
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line))
    .find(
      (message) =>
        message.reason === "compiler-artifact" &&
        message.target.name === "local" &&
        message.executable
    )?.executable;
  if (!executable) throw new Error("cargo built no `local` example");
  process.env.PP_SERVER_BIN = executable;
}
