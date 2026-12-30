export type SupportedPlatform = "linux" | "darwin" | "win32";
export type SupportedArchitecture = "x64" | "arm64";
export const PRODUCTS = ["monoize", "monoize-lite"] as const;
export type Product = (typeof PRODUCTS)[number];

export interface NativeTarget {
  readonly rustTarget: string;
  readonly versionSuffix: string;
  readonly platform: SupportedPlatform;
  readonly architecture: SupportedArchitecture;
}

export const NATIVE_TARGETS: readonly NativeTarget[] = [
  {
    rustTarget: "x86_64-unknown-linux-musl",
    versionSuffix: "linux-x64",
    platform: "linux",
    architecture: "x64",
  },
  {
    rustTarget: "aarch64-unknown-linux-musl",
    versionSuffix: "linux-arm64",
    platform: "linux",
    architecture: "arm64",
  },
  {
    rustTarget: "aarch64-apple-darwin",
    versionSuffix: "darwin-arm64",
    platform: "darwin",
    architecture: "arm64",
  },
  {
    rustTarget: "x86_64-pc-windows-msvc",
    versionSuffix: "win32-x64",
    platform: "win32",
    architecture: "x64",
  },
] as const;

export function nativeTargetFor(
  platform: string,
  architecture: string,
): NativeTarget | undefined {
  return NATIVE_TARGETS.find(
    (target) => target.platform === platform && target.architecture === architecture,
  );
}

export function nativeTargetForRustTarget(rustTarget: string): NativeTarget | undefined {
  return NATIVE_TARGETS.find((target) => target.rustTarget === rustTarget);
}

export function platformVersion(version: string, target: NativeTarget): string {
  return `${version}-${target.versionSuffix}`;
}

export function packageAlias(product: Product, target: NativeTarget): string {
  return `${product}-${target.versionSuffix}`;
}

export function executableName(product: Product, target: NativeTarget): string {
  return target.platform === "win32" ? `${product}.exe` : product;
}
