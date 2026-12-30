import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  renameSync,
  rmSync,
} from "node:fs";
import { basename, join } from "node:path";
import { sign } from "./apple-tools";
import {
  desktop,
  frontend,
  licences,
  root,
  run,
  target,
  version,
} from "./package";
const output = join(target, "Monoize.app");

const triple = "aarch64-apple-darwin";
const release =
  process.platform === "linux" ? join(triple, "release") : "release";

function plist(version: string) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "https://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>io.monoize.desktop</string>
  <key>CFBundleName</key><string>Monoize</string>
  <key>CFBundleExecutable</key><string>Monoize</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>Monoize.icns</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array>
    <string>en</string><string>zh-Hans</string><string>zh-Hant</string><string>ja</string>
  </array>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
`;
}

async function bundle(stage: string) {
  const app = join(stage, "Monoize.app");
  const contents = join(app, "Contents");
  const bin = join(contents, "MacOS");
  const resources = join(contents, "Resources");
  const notices = join(resources, "Licenses");
  mkdirSync(bin, { recursive: true });
  mkdirSync(notices, { recursive: true });
  copyFileSync(join(target, release, "monoize-desktop"), join(bin, "Monoize"));
  copyFileSync(
    join(root, "target", release, "monoize-lite"),
    join(bin, "monoize-lite"),
  );
  await Bun.write(join(contents, "Info.plist"), plist(version.split("-")[0]));
  copyFileSync(
    join(desktop, "assets/Monoize.icns"),
    join(resources, "Monoize.icns"),
  );
  for (const source of licences())
    copyFileSync(source, join(notices, basename(source)));
  await sign(stage, app);
  const previous = join(stage, "old.app");
  const replace = existsSync(output);
  if (replace) renameSync(output, previous);
  try {
    renameSync(app, output);
  } catch (error) {
    if (replace) renameSync(previous, output);
    throw error;
  }
}

if (process.platform !== "darwin" && process.platform !== "linux")
  throw new Error("Building Monoize.app requires macOS or Linux");
if (!process.argv.includes("--prebuilt")) {
  const build =
    process.platform === "linux"
      ? ["cargo", "zigbuild", "--target", triple]
      : [Bun.which("mbx") ?? "cargo", "build"];
  run(frontend, "bun", "run", "build:desktop");
  run(root, ...build, "--release", "--locked", "-p", "monoize-lite");
  run(desktop, ...build, "--release", "--locked");
}
const stage = mkdtempSync(join(target, ".bundle-"));
try {
  await bundle(stage);
  console.log(output);
} finally {
  rmSync(stage, { recursive: true, force: true });
}
