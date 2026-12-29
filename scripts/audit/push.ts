import { $ } from "bun";
import {
  existsSync,
  mkdtempSync,
  mkdirSync,
  rmSync,
  copyFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";

const root = process.cwd();
const policy = join(import.meta.dir, "deny.toml");
const remote = Bun.argv[2];

function revision(ref: string) {
  const result = Bun.spawnSync([
    "git",
    "rev-parse",
    "--verify",
    "--quiet",
    "--end-of-options",
    `${ref}^{commit}`,
  ]);
  return result.success ? result.stdout.toString().trim() : null;
}

type Block = { occurrences: number; locations: string };
type Duplicate = {
  "@tokens": string;
  codefragment: string;
  file: { "@path": string; "@line": string }[];
};

function duplicates(tree: string, lang: string, count: number) {
  const blocks = new Map<string, Block>();
  if (!count) return blocks;
  const result = Bun.spawnSync(
    [
      "pmd",
      "cpd",
      "--minimum-tokens",
      "100",
      "--no-fail-on-violation",
      "--format",
      "xml",
      "--language",
      lang,
      "--dir",
      tree,
    ],
    { stderr: "inherit", maxBuffer: 128 * 1024 * 1024 },
  );
  if (!result.success) throw new Error(`PMD CPD failed (${lang})`);
  const report = Bun.XML.parse(result.stdout.toString())["pmd-cpd"];
  const files = [report.file ?? []].flat();
  if (files.length !== count)
    throw new Error(`PMD read ${files.length}/${count} ${lang} files`);
  const groups: Duplicate[] = [report.duplication ?? []].flat();
  for (const group of groups) {
    const fragment = group.codefragment.replace(/\s+/g, " ").trim();
    const key = `${group["@tokens"]}:${lang}:${fragment}`;
    const locations = group.file.map((f) => {
      const file = relative(tree, f["@path"]).replace(
        /\.(tsx|[cm]ts|[cm]?jsx?)\.ts$/,
        ".$1",
      );
      return `${file}:${f["@line"]}`;
    });
    blocks.set(key, {
      occurrences: (blocks.get(key)?.occurrences ?? 0) + locations.length,
      locations: locations.join(", "),
    });
  }
  return blocks;
}

async function extract(dir: string, sha: string) {
  mkdirSync(dir);
  await $`git archive --format=tar ${sha} | tar -xf - -C ${dir}`;
}

function scanTree(dir: string) {
  // PMD's TypeScript collector silently ignores TSX. Feed it .ts names in an isolated copy.
  const ts = dir + "-ts";
  let rustFiles = 0;
  let tsFiles = 0;
  for (const path of new Bun.Glob("**/*").scanSync({
    cwd: dir,
    onlyFiles: true,
    dot: true,
  })) {
    if (path.endsWith(".rs")) rustFiles++;
    if (!/\.[cm]?[jt]sx?$/.test(path)) continue;
    const dest = join(ts, path.endsWith(".ts") ? path : `${path}.ts`);
    mkdirSync(resolve(dest, ".."), { recursive: true });
    copyFileSync(join(dir, path), dest);
    tsFiles++;
  }
  return new Map([
    ...duplicates(dir, "rust", rustFiles),
    ...duplicates(ts, "typescript", tsFiles),
  ]);
}

function check(dir: string, cmd: string[]) {
  const result = Bun.spawnSync(cmd, {
    cwd: dir,
    stdout: "inherit",
    stderr: "inherit",
    env: { ...process.env, CARGO_TARGET_DIR: join(root, "target/local-audit") },
  });
  if (!result.success)
    throw new Error(`${cmd[0]} failed for the outgoing commit`);
}

async function audit(head: string, base: string | null) {
  console.error(`Auditing outgoing ${head.slice(0, 12)}…`);
  mkdirSync("artifacts", { recursive: true });
  const dir = mkdtempSync(resolve("artifacts/push-audit-"));
  try {
    const tree = join(dir, "outgoing");
    await extract(tree, head);
    const cargo = existsSync(join(tree, "Cargo.toml"));
    if (cargo) {
      check(tree, [
        "cargo-deny",
        "--frozen",
        "--config",
        policy,
        "check",
        "--hide-inclusion-graph",
        "licenses",
        "sources",
        "advisories",
      ]);
    }
    const current = scanTree(tree);
    const prior = join(dir, "base");
    if (base && current.size) await extract(prior, base);
    const old =
      base && current.size ? scanTree(prior) : new Map<string, Block>();
    let failed = false;
    for (const [key, block] of current) {
      if (block.occurrences > (old.get(key)?.occurrences ?? 0)) {
        console.error(
          `New duplicate (${key.split(":", 1)[0]} tokens): ${block.locations}`,
        );
        failed = true;
      }
    }
    if (failed) throw new Error("Resolve new duplicate blocks before pushing");
    if (cargo) {
      check(tree, [
        Bun.which("mbx") ?? "cargo",
        "clippy",
        "--workspace",
        "--frozen",
        "--all-targets",
        "--",
        "-D",
        "warnings",
      ]);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

for (const update of (await Bun.stdin.text()).trim().split("\n")) {
  if (!update) continue;
  const [, local, , previous] = update.split(" ");
  if (/^0+$/.test(local)) continue;
  const head = revision(local);
  if (!head) throw new Error(`Cannot audit non-commit ${local}`);
  const creating = /^0+$/.test(previous);
  const base = creating
    ? (revision(`refs/remotes/${remote}/HEAD`) ??
      revision(`refs/remotes/${remote}/master`))
    : revision(previous);
  if (!creating && !base) {
    throw new Error(
      `Fetch ${remote} first: missing comparison commit ${previous}`,
    );
  }
  await audit(head, base);
}
