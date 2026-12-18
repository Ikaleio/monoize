import { createRequire } from "node:module";
import { resolve } from "node:path";
import { inspectSource } from "./rules";

function run(cmd: string[], input?: string) {
  return Bun.spawnSync(cmd, {
    stdin: input === undefined ? "ignore" : Buffer.from(input),
    stderr: "inherit",
    maxBuffer: 128 * 1024 * 1024,
  });
}

function git(args: string[], input?: string) {
  const result = run(["git", ...args], input);
  if (!result.success) throw new Error(`git ${args[0]} failed`);
  return result.stdout;
}

// Use object IDs, not worktree paths. This also honors a temporary GIT_INDEX_FILE.
function staged() {
  const raw = git([
    "diff",
    "--cached",
    "--raw",
    "--no-abbrev",
    "--find-renames",
    "--diff-filter=ACMRT",
    "-z",
  ]);
  const fields = raw.toString().split("\0");
  const files = [];
  for (let i = 0; fields[i];) {
    const [oldMode, mode, before, after, status] = fields[i++].split(" ");
    const from = fields[i++];
    const path = /^[RC]/.test(status) ? fields[i++] : from;
    if (!mode.startsWith("100") || !/\.(rs|[cm]?[jt]sx?)$/.test(path)) continue;
    const old = oldMode.startsWith(":100") && !status.startsWith("C");
    if (old && before === after && from === path) continue;
    files.push({ path, before: old ? before : "", after });
  }
  return files;
}

function readBlobs(ids: Set<string>) {
  const result = new Map<string, string>();
  ids.delete("");
  if (!ids.size) return result;
  const data = git(["cat-file", "--batch"], [...ids].join("\n") + "\n");
  let pos = 0;
  for (const id of ids) {
    const end = data.indexOf(10, pos);
    const [oid, type, size] = data.toString("ascii", pos, end).split(" ");
    if (oid !== id || type !== "blob") throw new Error(`Missing blob ${id}`);
    pos = end + 1;
    result.set(id, data.toString("utf8", pos, pos + Number(size)));
    pos += Number(size) + 1;
  }
  return result;
}

function fileLimit(path: string) {
  if (
    /^e2e\/|(?:^|\/)(?:tests?|__tests__)\/|(?:^|\/)tests\.rs$|(?:_tests?|\.test|\.spec)\./.test(
      path,
    )
  )
    return 1200;
  return path.endsWith(".rs") ? 800 : 700;
}

function lines(text: string) {
  if (!text) return 0;
  return text.split("\n").length - Number(text.endsWith("\n"));
}

const fromFrontend = createRequire(
  resolve(import.meta.dir, "../../frontend/package.json"),
);
async function formatted(path: string, source: string, old: string) {
  if (path.endsWith(".rs")) {
    const fmt = run(
      [
        "rustfmt",
        "--edition",
        "2024",
        "--emit",
        "stdout",
        "--config",
        "skip_children=true",
      ],
      source,
    );
    const clean = fmt.success && fmt.stdout.toString() === source;
    if (!clean)
      console.error(`${path}: rustfmt --edition 2024 (format the staged file)`);
    return clean;
  }
  const prettier = fromFrontend("prettier");
  // Existing packages use different styles. Do not force an unrelated file-wide rewrite.
  const options = { filepath: path };
  if (await prettier.check(source, options)) return true;
  if (old && !(await prettier.check(old, options))) return true;
  console.error(`${path}: run Prettier and stage the result`);
  return false;
}

const whitespace = run(["git", "diff", "--cached", "--check", "--no-ext-diff"]);
if (!whitespace.success) process.stderr.write(whitespace.stdout);
let failed = !whitespace.success;
const files = staged();
const blobs = readBlobs(new Set(files.flatMap((f) => [f.before, f.after])));
for (const { path, before, after } of files) {
  const source = blobs.get(after)!;
  const old = blobs.get(before) ?? "";
  const prior = lines(old);
  const count = lines(source);
  const limit = Math.max(fileLimit(path), prior);
  if (count > limit) {
    console.error(`${path}: ${count} lines, maximum ${limit} (HEAD: ${prior})`);
    failed = true;
  }
  if (source === old) continue;
  if (!inspectSource(path, source, old)) failed = true;
  if (!(await formatted(path, source, old))) failed = true;
}
if (failed) process.exit(1);
