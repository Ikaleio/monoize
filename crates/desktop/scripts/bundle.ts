import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  renameSync,
  rmSync,
} from "node:fs";
import { join, resolve } from "node:path";

const desktop = resolve(import.meta.dir, "..");
const root = resolve(desktop, "../..");
const frontend = join(root, "frontend");
const target = join(desktop, "target");
const output = join(target, "Monoize.app");

function run(cwd: string, ...cmd: string[]) {
  const result = Bun.spawnSync(cmd, {
    cwd,
    stdin: "ignore",
    stdout: "inherit",
    stderr: "inherit",
  });
  if (!result.success)
    throw new Error(cmd.join(" ") + " failed with exit " + result.exitCode);
}

function icon(stage: string, resources: string) {
  const icons = join(stage, "Monoize.iconset");
  const source = join(frontend, "public/monoize.svg");
  mkdirSync(icons);
  for (const size of [16, 32, 128, 256, 512]) {
    for (const scale of [1, 2]) {
      const pixels = String(size * scale);
      const suffix = scale === 2 ? "@2x" : "";
      const file = join(icons, `icon_${size}x${size}${suffix}.png`);
      run(
        stage,
        "sips",
        "-s",
        "format",
        "png",
        "-z",
        pixels,
        pixels,
        source,
        "--out",
        file,
      );
    }
  }
  run(
    stage,
    "iconutil",
    "-c",
    "icns",
    icons,
    "-o",
    join(resources, "Monoize.icns"),
  );
}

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
  const licences = join(resources, "Licenses");
  const fonts = join(frontend, "src/features/fonts");
  mkdirSync(bin, { recursive: true });
  mkdirSync(licences, { recursive: true });
  copyFileSync(join(target, "release/monoize-desktop"), join(bin, "Monoize"));
  copyFileSync(
    join(root, "target/release/monoize-lite"),
    join(bin, "monoize-lite"),
  );
  const manifest = Bun.TOML.parse(
    await Bun.file(join(root, "Cargo.toml")).text(),
  );
  const version = manifest.workspace.package.version.split("-")[0];
  await Bun.write(join(contents, "Info.plist"), plist(version));
  run(contents, "plutil", "-lint", "Info.plist");
  icon(stage, resources);
  const notices = readdirSync(fonts).filter((name) =>
    name.endsWith("-OFL.txt"),
  );
  if (!notices.length) throw new Error("No font licences found");
  for (const name of notices)
    copyFileSync(join(fonts, name), join(licences, name));
  // Sign inside out, so that the outer seal covers the bundled engine.
  run(bin, "codesign", "--force", "--sign", "-", "monoize-lite");
  run(stage, "codesign", "--force", "--sign", "-", app);
  run(stage, "codesign", "--verify", "--deep", "--strict", "--verbose=2", app);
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

if (process.platform !== "darwin")
  throw new Error("Building Monoize.app requires macOS");
run(frontend, "bun", "run", "build:desktop");
run(root, "mbx", "build", "--release", "--locked", "-p", "monoize-lite");
run(desktop, "mbx", "build", "--release", "--locked");
const stage = mkdtempSync(join(target, ".bundle-"));
try {
  await bundle(stage);
  console.log(output);
} finally {
  rmSync(stage, { recursive: true, force: true });
}
