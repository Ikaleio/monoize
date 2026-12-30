#!/usr/bin/env bun

import { createHash } from "node:crypto";
import { mkdir, readdir, realpath, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { NATIVE_TARGETS, PRODUCTS, nativeTargetFor, packageAlias, platformVersion, type Product } from "../src/targets.ts";

const PROJECT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

interface RegistryManifest {
  name: string;
  version: string;
  [key: string]: unknown;
}

interface RegistryHarness {
  readonly url: string;
  readonly downloadedVersions: string[];
  resetDownloads(): void;
  stop(): void;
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

async function run(command: string[], cwd: string, environment: NodeJS.ProcessEnv): Promise<void> {
  const child = Bun.spawn(command, {
    cwd,
    env: environment,
    stdin: "ignore",
    stdout: "inherit",
    stderr: "inherit",
  });
  const exitCode = await child.exited;
  if (exitCode !== 0) {
    throw new Error(`${command.join(" ")} failed with exit code ${exitCode}`);
  }
}

async function archiveManifest(archive: string): Promise<RegistryManifest> {
  const child = Bun.spawn(["tar", "-xOzf", archive, "package/package.json"], {
    stdout: "pipe",
    stderr: "pipe",
  });
  const [stdout, stderr, exitCode] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  if (exitCode !== 0) {
    throw new Error(`cannot read package manifest from ${archive}: ${stderr.trim()}`);
  }
  return JSON.parse(stdout) as RegistryManifest;
}

async function registryManifest(
  archive: string,
  tarballUrl: string,
): Promise<RegistryManifest> {
  const bytes = new Uint8Array(await Bun.file(archive).arrayBuffer());
  return {
    ...(await archiveManifest(archive)),
    dist: {
      tarball: tarballUrl,
      shasum: createHash("sha1").update(bytes).digest("hex"),
      integrity: `sha512-${createHash("sha512").update(bytes).digest("base64")}`,
    },
  };
}

async function startRegistry(packageDirectory: string, products: Product[], version: string): Promise<RegistryHarness> {
  const archiveByPath = new Map<string, string>();
  const downloadedVersions: string[] = [];
  const packages = new Map<string, Record<string, RegistryManifest>>();

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request) {
      const pathname = decodeURIComponent(new URL(request.url).pathname);
      const archive = archiveByPath.get(pathname);
      if (archive) {
        downloadedVersions.push(path.basename(archive));
        return new Response(Bun.file(archive));
      }
      const [, name, requested] = pathname.split("/");
      const versions = packages.get(name);
      if (versions && !requested) {
        return Response.json({
          name,
          "dist-tags": { latest: version },
          versions,
        });
      }
      if (versions?.[requested]) return Response.json(versions[requested]);
      return new Response("not found", { status: 404 });
    },
  });

  const registryUrl = `http://${server.hostname}:${server.port}`;
  for (const product of products) {
    const directory = path.join(packageDirectory, product);
    const versions: Record<string, RegistryManifest> = {};
    for (const filename of await readdir(directory)) {
      const archive = path.join(directory, filename);
      const route = `/${product}/-/${filename}`;
      const manifest = await registryManifest(archive, registryUrl + route);
      versions[manifest.version] = manifest;
      archiveByPath.set(route, archive);
    }
    packages.set(product, versions);
  }

  return {
    url: `${registryUrl}/`,
    downloadedVersions,
    resetDownloads() {
      downloadedVersions.length = 0;
    },
    stop() {
      server.stop(true);
    },
  };
}

async function verifyInstallation(project: string, product: Product, environment: NodeJS.ProcessEnv): Promise<void> {
  const current = nativeTargetFor(process.platform, process.arch);
  if (!current) {
    throw new Error(`unsupported verification platform: ${process.platform} (${process.arch})`);
  }

  const rootPackage = path.join(project, "node_modules", product, "package.json");
  if (!(await Bun.file(rootPackage).exists())) {
    throw new Error(`client did not install the root package: ${project}`);
  }

  const installed: string[] = [];
  const resolveFromRoot = createRequire(await realpath(rootPackage)).resolve;
  for (const target of NATIVE_TARGETS) {
    try {
      const alias = packageAlias(product, target);
      resolveFromRoot(`${alias}/package.json`);
      installed.push(alias);
    } catch {
      // A non-matching optional dependency must not resolve from the root package.
    }
  }
  const expected = packageAlias(product, current);
  if (JSON.stringify(installed) !== JSON.stringify([expected])) {
    throw new Error(
      `client installed the wrong platform package set; expected=${expected}; actual=${installed.join(",")}`,
    );
  }

  const binaryLink = path.join(
    project,
    "node_modules",
    ".bin",
    process.platform === "win32" ? `${product}.cmd` : product,
  );
  if (!(await Bun.file(binaryLink).exists())) {
    throw new Error(`client did not expose the ${product} binary link: ${project}`);
  }
  await run([binaryLink, "--version"], project, environment);
  const lite = product === "monoize" ? [binaryLink, "lite"] : [binaryLink];
  await run([...lite, "--help"], project, environment);
}

async function verifyClient(
  name: string,
  command: string[],
  products: Product[],
  rootTarballs: string[],
  workingDirectory: string,
  registry: RegistryHarness,
  expectedPlatformVersion: string,
): Promise<void> {
  const project = path.join(workingDirectory, name);
  await mkdir(project, { recursive: true });
  await Bun.write(
    path.join(project, "package.json"),
    `${JSON.stringify({ name: `monoize-${name}-verification`, private: true })}\n`,
  );
  const environment = {
    ...process.env,
    npm_config_cache: path.join(workingDirectory, "npm-cache"),
    npm_config_registry: registry.url,
    BUN_INSTALL_CACHE_DIR: path.join(workingDirectory, "bun-cache"),
  };
  registry.resetDownloads();
  await run([...command, ...rootTarballs], project, environment);

  const downloads = [...new Set(registry.downloadedVersions)].sort();
  const expected = products.map((product) => `${product}-${expectedPlatformVersion}.tgz`).sort();
  if (JSON.stringify(downloads) !== JSON.stringify(expected)) {
    throw new Error(
      `${name} downloaded the wrong native package set; expected=${expected.join(",")}; actual=${downloads.join(",")}`,
    );
  }
  for (const product of products) await verifyInstallation(project, product, environment);
}

async function main(): Promise<void> {
  const options = parseOptions(process.argv.slice(2));
  const tag = requiredOption(options, "tag");
  const version = tag.startsWith("v") ? tag.slice(1) : "";
  if (!version) {
    throw new Error(`invalid release tag: ${tag}`);
  }

  const current = nativeTargetFor(process.platform, process.arch);
  if (!current) {
    throw new Error(`unsupported verification platform: ${process.platform} (${process.arch})`);
  }
  const expectedPlatformVersion = platformVersion(version, current);
  const packageDirectory = path.resolve(requiredOption(options, "directory"));
  const pnpm = path.resolve(requiredOption(options, "pnpm"));
  const products = PRODUCTS.filter((name) => !options.has("product") || options.get("product") === name);
  if (!products.length) throw new Error("unknown product");
  const rootTarballs = products.map((product) => path.join(packageDirectory, product, `${product}-${version}.tgz`));
  const workingDirectory = path.join(PROJECT_ROOT, "target", "npm-client-verification");
  await rm(workingDirectory, { recursive: true, force: true });
  await mkdir(workingDirectory, { recursive: true });

  const registry = await startRegistry(packageDirectory, products, version);
  try {
    const clients = {
      npm: ["npm", "install", "--ignore-scripts", "--no-audit", "--no-fund"],
      bun: [process.execPath, "add", "--ignore-scripts"],
      // pnpm 11 no longer takes its registry from npm_config_registry.
      pnpm: [
        pnpm, "add", "--ignore-scripts", "--registry", registry.url,
        "--store-dir", path.join(workingDirectory, "pnpm-store"),
      ],
    };
    for (const [name, command] of Object.entries(clients)) {
      await verifyClient(name, command, products, rootTarballs, workingDirectory, registry, expectedPlatformVersion);
    }
    const prefix = path.join(workingDirectory, "global");
    const environment = {
      ...process.env,
      npm_config_registry: registry.url,
      npm_config_cache: path.join(workingDirectory, "npm-cache"),
    };
    await run(
      [...clients.npm, "--global", "--prefix", prefix, ...rootTarballs],
      workingDirectory,
      environment,
    );
    for (const product of products) {
      const bin = process.platform === "win32"
        ? path.join(prefix, `${product}.cmd`)
        : path.join(prefix, "bin", product);
      await run([bin, "--version"], workingDirectory, environment);
    }
  } finally {
    registry.stop();
  }

  const projects = (await readdir(workingDirectory, { withFileTypes: true }))
    .filter((entry) => entry.isDirectory() && ["bun", "npm", "pnpm"].includes(entry.name))
    .map((entry) => entry.name)
    .sort();
  console.log(`verified ${products.join(" and ")} installation with ${projects.join(", ")}`);
}

try {
  await main();
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`npm client verification error: ${message}`);
  process.exit(1);
}
