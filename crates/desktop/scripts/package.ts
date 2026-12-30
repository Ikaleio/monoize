import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  symlinkSync,
} from "node:fs";
import { basename, join, resolve } from "node:path";
import { diskImage } from "./apple-tools";

export const desktop = resolve(import.meta.dir, "..");
export const root = resolve(desktop, "../..");
export const frontend = join(root, "frontend");
export const target = join(desktop, "target");
const dist = join(target, "installers");
const manifest = Bun.TOML.parse(
  await Bun.file(join(root, "Cargo.toml")).text(),
);
export const version: string = manifest.workspace.package.version;
const prefix = join(dist, `monoize-desktop-v${version}`);

export function run(cwd: string, ...cmd: string[]) {
  const result = Bun.spawnSync(cmd, {
    cwd,
    stdin: "ignore",
    stdout: "inherit",
    stderr: "inherit",
  });
  if (!result.success)
    throw new Error(cmd.join(" ") + " failed with exit " + result.exitCode);
}

async function checksum(path: string) {
  const hash = new Bun.CryptoHasher("sha256");
  for await (const chunk of Bun.file(path).stream()) hash.update(chunk);
  const line = `${hash.digest("hex")}  ${basename(path)}`;
  await Bun.write(`${path}.sha256`, `${line}\n`);
  console.log(line);
}

export function licences() {
  const fonts = join(frontend, "src/features/fonts");
  const notices = readdirSync(fonts).filter((file) =>
    file.endsWith("-OFL.txt"),
  );
  if (!notices.length) throw new Error("No font licences found");
  return [join(root, "LICENSE"), ...notices.map((file) => join(fonts, file))];
}

async function dmg(stage: string) {
  const path = `${prefix}-macos-arm64.dmg`;
  run(desktop, "bun", "scripts/bundle.ts", "--prebuilt");
  const folder = join(stage, "volume");
  mkdirSync(folder);
  cpSync(join(target, "Monoize.app"), join(folder, "Monoize.app"), {
    recursive: true,
  });
  symlinkSync("/Applications", join(folder, "Applications"));
  await diskImage(stage, folder, path);
  await checksum(path);
}

async function linux(stage: string) {
  const arm = process.arch === "arm64";
  const triple = `${arm ? "aarch64" : "x86_64"}-unknown-linux-musl`;
  const lite = join(root, "target", triple, "release/monoize-lite");
  const config = join(stage, "nfpm.yaml");
  const contents = [
    { src: lite, dst: "/usr/bin/monoize-lite" },
    {
      src: join(target, "release/monoize-desktop"),
      dst: "/usr/bin/monoize-desktop",
    },
    {
      src: "assets/monoize.desktop",
      dst: "/usr/share/applications/monoize.desktop",
    },
    {
      src: join(frontend, "public/monoize.svg"),
      dst: "/usr/share/icons/hicolor/scalable/apps/monoize.svg",
    },
    ...licences().map((src) => ({
      src,
      dst: `/usr/share/licenses/monoize-desktop/${basename(src)}`,
    })),
  ];
  await Bun.write(
    config,
    JSON.stringify({
      name: "monoize-desktop",
      version,
      arch: arm ? "arm64" : "amd64",
      maintainer: "Ikaleio <Ikaleio@users.noreply.github.com>",
      homepage: "https://github.com/Ikaleio/monoize",
      license: "MIT",
      section: "utils",
      description:
        "Monoize desktop app and local AI gateway\nBefore removing this package, each user should quit Monoize and run monoize-lite uninstall to restore client settings and remove their login service.",
      contents,
      overrides: {
        deb: {
          depends: [
            "libc6 (>= 2.35)",
            "libgtk-3-0",
            "libwebkit2gtk-4.1-0",
            "libwayland-client0",
            "dbus-user-session",
            "systemd",
            "libpam-systemd",
            "xdg-utils",
            "ca-certificates",
          ],
        },
        rpm: {
          depends: [
            "glibc >= 2.35",
            "gtk3",
            "webkit2gtk4.1",
            "libwayland-client",
            "dbus",
            "systemd",
            "systemd-pam",
            "xdg-utils",
            "ca-certificates",
          ],
        },
      },
    }),
  );
  for (const format of ["deb", "rpm"]) {
    const path = `${prefix}-linux-${process.arch}.${format}`;
    run(
      desktop,
      "nfpm",
      "package",
      "--config",
      config,
      "--packager",
      format,
      "--target",
      path,
    );
    await checksum(path);
  }
}

async function windows(stage: string) {
  const path = `${prefix}-windows-x64-setup.exe`;
  run(
    desktop,
    "powershell.exe",
    "-NoProfile",
    "-ExecutionPolicy",
    "RemoteSigned",
    "-File",
    "scripts/windows.ps1",
    version,
    stage,
    path,
  );
  await checksum(path);
}

if (import.meta.main) {
  mkdirSync(dist, { recursive: true });
  const stage = mkdtempSync(join(target, ".package-"));
  try {
    if (
      (process.platform === "darwin" && process.arch === "arm64") ||
      (process.platform === "linux" && process.argv.includes("--macos"))
    )
      await dmg(stage);
    else if (process.platform === "linux") await linux(stage);
    else if (process.platform === "win32" && process.arch === "x64")
      await windows(stage);
    else throw new Error("Unsupported desktop target");
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}
