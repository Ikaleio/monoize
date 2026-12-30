import { join } from "node:path";
import { $ } from "bun";

const signer = {
  "x86_64-unknown-linux-musl":
    "dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002",
  "aarch64-unknown-linux-musl":
    "4af92c87ddf52f5f2d1258a3b4e56c7dcb8f1b2468df744976c5f139e031961f",
  "x86_64-apple-darwin":
    "14ef11bedd51a8d95eafd767939ae96d5900e5a61511bef75bb21db6e7c74140",
  "aarch64-apple-darwin":
    "d1a532150adaf90048260d76359261aa716abafc45c53c5dc18845029184334a",
};
const writer = {
  x86_64: "baab48b0680873d222c7e1cfc177d43896a5e10d02622f69699e92cfdb309860",
  aarch64: "769acc6615accba9ef59bda4e535e720e5ff3ff2ed2ac63f5e884e0831885676",
};

async function tool(dir: string, url: string, hash: string, member: string) {
  const archive = join(dir, "tool.tar");
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: ${response.status}`);
  const data = await response.bytes();
  if (new Bun.CryptoHasher("sha256").update(data).digest("hex") !== hash)
    throw new Error(`Checksum mismatch: ${url}`);
  await Bun.write(archive, data);
  await $`tar -xf ${archive} -C ${dir} ${member}`;
  return join(dir, member);
}

function architecture() {
  if (process.arch === "arm64") return "aarch64";
  if (process.arch === "x64") return "x86_64";
  throw new Error(`Unsupported builder: ${process.arch}`);
}

/** rcodesign signs the nested engine before sealing the outer application. */
export async function sign(dir: string, app: string) {
  const os =
    process.platform === "linux" ? "unknown-linux-musl" : "apple-darwin";
  const platform = `${architecture()}-${os}` as const;
  const name = `apple-codesign-0.29.0-${platform}`;
  const binary = await tool(
    dir,
    `https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign/0.29.0/${name}.tar.gz`,
    signer[platform],
    `${name}/rcodesign`,
  );
  await $`${binary} sign ${app}`;
}

/** AppleCross writes HFS+ in UDIF without a mount, a loop device, or elevated rights. */
export async function diskImage(dir: string, folder: string, output: string) {
  if (process.platform === "darwin") {
    await $`hdiutil create -ov -volname Monoize -format UDZO -srcfolder ${folder} ${output}`;
    return;
  }
  const arch = architecture();
  const binary = await tool(
    dir,
    `https://github.com/apple-cross-toolchain/rules_applecross/releases/download/ported-tools-0.0.181/dmg-linux-${arch}.tar.zst`,
    writer[arch],
    "bin/dmg",
  );
  const now = Math.floor(Date.now() / 1000);
  await $`${binary} create --volname Monoize --format UDZO --uid 99 --gid 99 --time ${now} --srcfolder ${folder} ${output}`;
}
