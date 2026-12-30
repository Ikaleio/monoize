#!/usr/bin/env bun

import { createHash } from "node:crypto";
import { chmod, copyFile, mkdir, readdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  NATIVE_TARGETS,
  PRODUCTS,
  executableName,
  nativeTargetForRustTarget,
  packageAlias,
  platformVersion,
  type NativeTarget,
  type Product,
} from "../src/targets.ts";

const PROJECT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const DESCRIPTIONS: Record<Product, string> = {
  monoize: "A protocol-normalizing AI gateway with provider routing, fail-forward, transforms, and billing.",
  "monoize-lite": "A local AI gateway with TOML configuration, no database and no dashboard.",
};
const REPOSITORY = {
  type: "git",
  url: "git+https://github.com/Ikaleio/monoize.git",
};
const AVAILABILITY_POLL_MS = 20_000;
// npm accepts a package before it can serve it. The slowest one of 2.0.2 took 18 minutes.
const AVAILABILITY_TIMEOUT_MS = 45 * 60_000;

interface PackageManifest {
  name: string;
  version: string;
  [key: string]: unknown;
}

function parseOptions(args: string[]): Map<string, string> {
  const options = new Map<string, string>();
  for (let index = 0; index < args.length; index += 2) {
    const key = args[index];
    const value = args[index + 1];
    if (!key?.startsWith("--") || value === undefined) {
      throw new Error(`invalid option list near ${key ?? "<end>"}`);
    }
    options.set(key.slice(2), value);
  }
  return options;
}

function requiredOption(options: Map<string, string>, name: string): string {
  const value = options.get(name);
  if (!value) {
    throw new Error(`missing --${name}`);
  }
  return value;
}

async function cargoVersion(): Promise<string> {
  const manifest = Bun.TOML.parse(await Bun.file(path.join(PROJECT_ROOT, "Cargo.toml")).text()) as {
    workspace?: { package?: { version?: unknown } };
  };
  const version = manifest.workspace?.package?.version;
  if (typeof version !== "string" || version.length === 0) {
    throw new Error("Cargo.toml does not contain a workspace package version");
  }
  return version;
}

async function versionForTag(tag: string): Promise<string> {
  const version = await cargoVersion();
  const expected = `v${version}`;
  if (tag !== expected) {
    throw new Error(`release tag ${tag} does not match Cargo version ${version}; expected ${expected}`);
  }
  return version;
}

async function resetDirectory(directory: string): Promise<void> {
  const resolved = path.resolve(directory);
  if (resolved === PROJECT_ROOT || !resolved.startsWith(`${PROJECT_ROOT}${path.sep}`)) {
    throw new Error(`generated package directory must be inside ${PROJECT_ROOT}`);
  }
  await rm(resolved, { recursive: true, force: true });
  await mkdir(resolved, { recursive: true });
}

async function writeManifest(directory: string, manifest: PackageManifest): Promise<void> {
  await Bun.write(path.join(directory, "package.json"), `${JSON.stringify(manifest, null, 2)}\n`);
}

async function copyPackageDocuments(directory: string, includeReadme: boolean): Promise<void> {
  await copyFile(path.join(PROJECT_ROOT, "LICENSE"), path.join(directory, "LICENSE"));
  if (includeReadme) {
    await copyFile(path.join(PROJECT_ROOT, "README.md"), path.join(directory, "README.md"));
  }
}

function rootManifest(product: Product, version: string): PackageManifest {
  const optionalDependencies = Object.fromEntries(
    NATIVE_TARGETS.map((target) => [
      packageAlias(product, target),
      `npm:${product}@${platformVersion(version, target)}`,
    ]),
  );
  return {
    name: product,
    version,
    description: DESCRIPTIONS[product],
    license: "MIT",
    type: "module",
    bin: { [product]: `bin/${product}.js` },
    engines: { node: ">=18" },
    files: ["bin"],
    repository: REPOSITORY,
    homepage: "https://github.com/Ikaleio/monoize#readme",
    bugs: "https://github.com/Ikaleio/monoize/issues",
    optionalDependencies,
    publishConfig: { access: "public" },
  };
}

function platformManifest(product: Product, version: string, target: NativeTarget): PackageManifest {
  return {
    name: product,
    version: platformVersion(version, target),
    description: `${DESCRIPTIONS[product]} Native binary for ${target.platform} ${target.architecture}.`,
    license: "MIT",
    os: [target.platform],
    cpu: [target.architecture],
    engines: { node: ">=18" },
    files: ["bin"],
    repository: REPOSITORY,
    homepage: "https://github.com/Ikaleio/monoize#readme",
    publishConfig: { access: "public" },
  };
}

async function stageRoot(product: Product, tag: string, outputDirectory: string): Promise<void> {
  const version = await versionForTag(tag);
  const packageDirectory = path.resolve(outputDirectory, product);
  await resetDirectory(packageDirectory);
  const binDirectory = path.join(packageDirectory, "bin");
  await mkdir(binDirectory, { recursive: true });

  const build = await Bun.build({
    entrypoints: [path.join(PROJECT_ROOT, "npm/src/cli.ts")],
    target: "node",
    format: "esm",
    minify: true,
    outdir: binDirectory,
    naming: `${product}.js`,
    define: { MONOIZE_PACKAGE: JSON.stringify(product) },
  });
  if (!build.success) {
    const messages = build.logs.map((log) => log.message).join("\n");
    throw new Error(`launcher build failed${messages ? `:\n${messages}` : ""}`);
  }
  await chmod(path.join(binDirectory, `${product}.js`), 0o755);
  await writeManifest(packageDirectory, rootManifest(product, version));
  await copyPackageDocuments(packageDirectory, true);
}

async function stagePlatform(
  product: Product,
  tag: string,
  rustTarget: string,
  binary: string,
  outputDirectory: string,
): Promise<void> {
  const version = await versionForTag(tag);
  const target = nativeTargetForRustTarget(rustTarget);
  if (!target) {
    throw new Error(`unsupported Rust target: ${rustTarget}`);
  }

  const source = path.resolve(binary);
  if (!(await Bun.file(source).exists())) {
    throw new Error(`native executable does not exist: ${source}`);
  }

  const packageDirectory = path.resolve(outputDirectory, packageAlias(product, target));
  await resetDirectory(packageDirectory);
  const binDirectory = path.join(packageDirectory, "bin");
  await mkdir(binDirectory, { recursive: true });
  const destination = path.join(binDirectory, executableName(product, target));
  await copyFile(source, destination);
  if (target.platform !== "win32") {
    await chmod(destination, 0o755);
  }
  await writeManifest(packageDirectory, platformManifest(product, version, target));
  await copyPackageDocuments(packageDirectory, false);
}

async function packageDirectories(packagesDirectory: string, outputDirectory: string): Promise<void> {
  const source = path.resolve(packagesDirectory);
  const output = path.resolve(outputDirectory);
  await mkdir(output, { recursive: true });
  const entries = await readdir(source, { withFileTypes: true });
  const packageDirectories = entries
    .filter((entry) => entry.isDirectory())
    .map((entry) => path.join(source, entry.name))
    .sort();
  if (packageDirectories.length === 0) {
    throw new Error(`no staged packages in ${source}`);
  }

  for (const directory of packageDirectories) {
    const child = Bun.spawn(
      [process.execPath, "pm", "pack", "--destination", output, "--ignore-scripts"],
      { cwd: directory, stdin: "inherit", stdout: "inherit", stderr: "inherit" },
    );
    const exitCode = await child.exited;
    if (exitCode !== 0) {
      throw new Error(`bun pm pack failed for ${directory} with exit code ${exitCode}`);
    }
  }
}

function expectedTarballs(product: Product, version: string, targets: readonly NativeTarget[]): string[] {
  return [
    `${product}-${version}.tgz`,
    ...targets.map((target) => `${product}-${platformVersion(version, target)}.tgz`),
  ].sort();
}

async function archiveText(archive: string, entry: string): Promise<string> {
  const child = Bun.spawn(["tar", "-xOzf", archive, entry], {
    stdout: "pipe",
    stderr: "pipe",
  });
  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  if (exitCode !== 0) {
    throw new Error(`cannot read ${entry} from ${archive}: ${stderr.trim()}`);
  }
  return stdout;
}

async function archiveEntries(archive: string): Promise<string[]> {
  const child = Bun.spawn(["tar", "-tzf", archive], { stdout: "pipe", stderr: "pipe" });
  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  if (exitCode !== 0) {
    throw new Error(`cannot list ${archive}: ${stderr.trim()}`);
  }
  return stdout
    .split("\n")
    .map((entry) => entry.trim())
    .filter(Boolean);
}

async function verifyRootArchive(archive: string, product: Product, version: string): Promise<void> {
  const manifest = JSON.parse(await archiveText(archive, "package/package.json")) as PackageManifest;
  const expected = rootManifest(product, version);
  if (
    manifest.name !== product ||
    manifest.version !== version ||
    JSON.stringify(manifest.bin) !== JSON.stringify(expected.bin) ||
    JSON.stringify(manifest.optionalDependencies) !== JSON.stringify(expected.optionalDependencies)
  ) {
    throw new Error(`invalid root package manifest in ${archive}`);
  }
  const entries = await archiveEntries(archive);
  if (!entries.includes(`package/bin/${product}.js`)) {
    throw new Error(`root package does not contain bin/${product}.js: ${archive}`);
  }
}

async function verifyPlatformArchive(
  archive: string,
  product: Product,
  version: string,
  target: NativeTarget,
): Promise<void> {
  const manifest = JSON.parse(await archiveText(archive, "package/package.json")) as PackageManifest;
  if (
    manifest.name !== product ||
    manifest.version !== platformVersion(version, target) ||
    JSON.stringify(manifest.os) !== JSON.stringify([target.platform]) ||
    JSON.stringify(manifest.cpu) !== JSON.stringify([target.architecture]) ||
    "bin" in manifest
  ) {
    throw new Error(`invalid platform package manifest in ${archive}`);
  }
  const entries = await archiveEntries(archive);
  const expectedExecutable = `package/bin/${executableName(product, target)}`;
  const nativeExecutables = entries.filter((entry) => entry.startsWith("package/bin/"));
  if (nativeExecutables.length !== 1 || nativeExecutables[0] !== expectedExecutable) {
    throw new Error(`platform package contains the wrong native executable: ${archive}`);
  }
}

async function verifyPackageSet(product: Product, tag: string, directory: string): Promise<readonly NativeTarget[]> {
  const version = await versionForTag(tag);
  const packageDirectory = path.resolve(directory);
  const actual = (await readdir(packageDirectory)).sort();
  const presentTargets = NATIVE_TARGETS.filter((target) =>
    actual.includes(`${product}-${platformVersion(version, target)}.tgz`),
  );
  if (presentTargets.length === 0) {
    throw new Error("npm package set contains no platform package");
  }
  const expected = expectedTarballs(product, version, presentTargets);
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(
      `npm package set mismatch; expected=${JSON.stringify(expected)}; actual=${JSON.stringify(actual)}`,
    );
  }

  await verifyRootArchive(path.join(packageDirectory, `${product}-${version}.tgz`), product, version);
  for (const target of presentTargets) {
    const archive = path.join(
      packageDirectory,
      `${product}-${platformVersion(version, target)}.tgz`,
    );
    await verifyPlatformArchive(archive, product, version, target);
  }
  return presentTargets;
}

/** Reads a field of a published version, or `undefined` if npm does not list the version. */
async function publishedField(product: Product, versionOrTag: string, field: string): Promise<string | undefined> {
  const child = Bun.spawn(["npm", "view", `${product}@${versionOrTag}`, field, "--json"], {
    stdout: "pipe",
    stderr: "ignore",
  });
  const [stdout, exitCode] = await Promise.all([new Response(child.stdout).text(), child.exited]);
  if (exitCode !== 0 || !stdout.trim()) {
    return undefined;
  }
  // npm 12 wraps the value in a list. Older versions do not.
  const [value] = [JSON.parse(stdout) as string | string[]].flat();
  return value;
}

async function publishArchive(
  archive: string,
  product: Product,
  version: string,
  distTag: string,
): Promise<void> {
  const bytes = new Uint8Array(await Bun.file(archive).arrayBuffer());
  const localIntegrity = `sha512-${createHash("sha512").update(bytes).digest("base64")}`;
  const remoteIntegrity = await publishedField(product, version, "dist.integrity");

  if (remoteIntegrity) {
    if (remoteIntegrity !== localIntegrity) {
      throw new Error(`npm already contains ${product}@${version} with different bytes`);
    }
    const taggedVersion = await publishedField(product, distTag, "version");
    if (taggedVersion !== version) {
      throw new Error(
        `npm already contains ${product}@${version}, but dist-tag ${distTag} does not resolve to it`,
      );
    }
    return;
  }

  await runNpm(["publish", archive, "--access", "public", "--tag", distTag]);
}

/** Whether a client could install this version now. A failed check counts as no. */
async function isDownloadable(product: Product, version: string): Promise<boolean> {
  const tarball = await publishedField(product, version, "dist.tarball");
  if (!tarball) {
    return false;
  }
  const response = await fetch(tarball, { method: "HEAD" }).catch(() => undefined);
  return response?.ok ?? false;
}

async function waitUntilDownloadable(product: Product, versions: string[]): Promise<void> {
  const deadline = Date.now() + AVAILABILITY_TIMEOUT_MS;
  let waiting = versions;
  while (true) {
    const downloadable = await Promise.all(waiting.map((version) => isDownloadable(product, version)));
    waiting = waiting.filter((_, index) => !downloadable[index]);
    if (waiting.length === 0) {
      return;
    }
    if (Date.now() >= deadline) {
      throw new Error(
        `the root package is not published, because npm does not serve ${waiting.join(", ")} yet; ` +
          "run this job again once it does",
      );
    }
    console.log(`waiting for npm to serve ${waiting.join(", ")}`);
    await Bun.sleep(AVAILABILITY_POLL_MS);
  }
}

async function runNpm(args: string[]): Promise<void> {
  const child = Bun.spawn(["npm", ...args], {
    stdin: "inherit",
    stdout: "inherit",
    stderr: "inherit",
  });
  const exitCode = await child.exited;
  if (exitCode !== 0) {
    throw new Error(`npm ${args.join(" ")} failed with exit code ${exitCode}`);
  }
}

async function publishPackageSet(product: Product, tag: string, directory: string): Promise<void> {
  const presentTargets = await verifyPackageSet(product, tag, directory);
  if (presentTargets.length !== NATIVE_TARGETS.length) {
    throw new Error(`refusing to publish ${product} without all platform packages`);
  }
  const version = await versionForTag(tag);
  const packageDirectory = path.resolve(directory);

  for (const target of presentTargets) {
    const targetVersion = platformVersion(version, target);
    await publishArchive(
      path.join(packageDirectory, `${product}-${targetVersion}.tgz`),
      product,
      targetVersion,
      `platform-${target.versionSuffix}`,
    );
  }
  // Clients skip an optional dependency that they cannot download, and the launcher then has no
  // binary to start.
  await waitUntilDownloadable(product, presentTargets.map((target) => platformVersion(version, target)));
  await publishArchive(
    path.join(packageDirectory, `${product}-${version}.tgz`),
    product,
    version,
    "latest",
  );
}

function usage(): string {
  return [
    "usage:",
    "  bun npm/scripts/package.ts stage-root --product <name> --tag <tag> --output-dir <dir>",
    "  bun npm/scripts/package.ts stage-platform --product <name> --tag <tag> --target <rust-target> --binary <path> --output-dir <dir>",
    "  bun npm/scripts/package.ts pack --packages-dir <dir> --output-dir <dir>",
    "  bun npm/scripts/package.ts verify --product <name> --tag <tag> --directory <dir>",
    "  bun npm/scripts/package.ts publish --product <name> --tag <tag> --directory <dir>",
  ].join("\n");
}

async function main(): Promise<void> {
  const [command, ...args] = process.argv.slice(2);
  const options = parseOptions(args);
  if (command === "pack") {
    await packageDirectories(requiredOption(options, "packages-dir"), requiredOption(options, "output-dir"));
    return;
  }
  const product = PRODUCTS.find((name) => name === options.get("product"));
  if (!product) throw new Error(`expected --product ${PRODUCTS.join(" or ")}`);
  const tag = requiredOption(options, "tag");
  switch (command) {
    case "stage-root":
      await stageRoot(product, tag, requiredOption(options, "output-dir"));
      break;
    case "stage-platform":
      await stagePlatform(
        product,
        tag,
        requiredOption(options, "target"),
        requiredOption(options, "binary"),
        requiredOption(options, "output-dir"),
      );
      break;
    case "verify":
      await verifyPackageSet(product, tag, requiredOption(options, "directory"));
      break;
    case "publish":
      await publishPackageSet(product, tag, requiredOption(options, "directory"));
      break;
    default:
      throw new Error(usage());
  }
}

try {
  await main();
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`npm package error: ${message}`);
  process.exit(1);
}
