#!/bin/sh
# Execute only after the shell has parsed the complete group, even when piped into sh.
{
monoize_install() {
    set -eu
    die() { printf '%s\n' "$*" >&2; exit 1; }
    fetch() {
        if command -v curl >/dev/null 2>&1; then
            curl -fsSL --proto '=https' --max-time 600 -o "$2" "$1"
        elif command -v wget >/dev/null 2>&1; then
            if wget --help 2>&1 | grep -q -- '--https-only'; then
                wget --https-only -q -T 60 -O "$2" "$1"
            else
                wget -q -T 60 -O "$2" "$1"
            fi
        else
            die 'Install curl or wget, then run this command again.'
        fi
    }
    version_of() {
        output=$("$1" --version) || return 1
        printf '%s\n' "${output#monoize }"
    }
    valid() {
        printf '%s\n' "$1" | grep -Eq '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
    }
    newer() {
        awk -v old="$1" -v new="$2" 'BEGIN {
            split(old,a,"[.]"); split(new,b,"[.]")
            for (i=1;i<=3;i++) if (a[i]+0 != b[i]+0) exit !(a[i]+0 > b[i]+0)
            exit 1
        }'
    }

    base=https://monoize.dev/releases
    product=${1:-monoize-lite}
    case "$product" in monoize|monoize-lite) ;; *) die 'Choose monoize-lite or monoize.' ;; esac
    [ "$#" -le 2 ] || die 'Usage: install.sh [monoize-lite|monoize] [vX.Y.Z]'
    case "$(uname -s):$(uname -m)" in
        Linux:x86_64|Linux:amd64) target=x86_64-unknown-linux-musl ;;
        Linux:aarch64|Linux:arm64) target=aarch64-unknown-linux-musl ;;
        Darwin:arm64) target=aarch64-apple-darwin ;;
        *) die 'Supported systems: Linux x64/arm64 and Apple silicon macOS.' ;;
    esac
    dir=${MONOIZE_INSTALL_DIR:-${HOME:+"$HOME/.local/bin"}}
    [ -n "$dir" ] || die 'Set MONOIZE_INSTALL_DIR or HOME to choose an installation directory.'
    while [ "$dir" != / ] && [ "${dir%/}" != "$dir" ]; do dir=${dir%/}; done
    case "$dir" in /*) ;; *) die 'Set MONOIZE_INSTALL_DIR to an absolute path.' ;; esac
    mkdir -p "$dir" || die "Cannot create $dir; set MONOIZE_INSTALL_DIR to a writable user directory."
    work=$(mktemp -d "$dir/.monoize.XXXXXXXX") || die "Cannot write to $dir; set MONOIZE_INSTALL_DIR to a writable user directory."
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM
    version=${2:-latest}
    if [ "$version" = latest ]; then
        fetch "$base/latest.json" "$work/latest.json"
        version=$(sed -n 's/^[[:space:]]*"version":[[:space:]]*"\([0-9.]*\)".*/\1/p' "$work/latest.json")
    fi
    version=${version#v}
    case "$version" in *[!0-9.]*) die 'Invalid release version.' ;; esac
    valid "$version" || die 'Expected a stable release version such as v2.0.3.'
    dest="$dir/$product"
    if [ -L "$dest" ]; then die "Refusing to replace a symlink: $dest"; fi
    if [ -e "$dest" ]; then
        [ -f "$dest" ] && [ -x "$dest" ] || die "Cannot replace $dest."
        old=$(version_of "$dest") || die "Cannot identify $dest."
        valid "$old" || die "Unexpected installed version: $old"
        if newer "$old" "$version"; then die "Keeping newer $product $old; refusing a downgrade to $version."; fi
        if [ "$old" = "$version" ]; then printf '%s\n' "$dest is already at $version."; exit 0; fi
    fi
    name="$product-v$version-$target"
    file="$name.tar.gz"
    fetch "$base/v$version/$file.sha256" "$work/checksum"
    fetch "$base/v$version/$file" "$work/$file"
    if command -v sha256sum >/dev/null 2>&1; then
        digest=$(sha256sum < "$work/$file")
    else
        digest=$(shasum -a 256 < "$work/$file")
    fi
    [ "$(cat "$work/checksum")" = "${digest%% *}  $file" ] || die "SHA-256 check failed for $file."
    tar -xzf "$work/$file" -C "$work" "$name/$product"
    staged="$work/$name/$product"
    [ -f "$staged" ] && [ ! -L "$staged" ] || die 'Missing executable in archive.'
    chmod 755 "$staged"
    [ "$(version_of "$staged")" = "$version" ] || die 'The new executable did not report the expected version.'
    mv -f "$staged" "$dest"
    printf '%s\n' "Installed $product $version at $dest."
    case ":$PATH:" in *":$dir:"*) ;; *) printf '%s\n' "Add this directory to PATH: $dir" ;; esac
    if [ "$product" = monoize-lite ] && [ -n "${old:-}" ]; then
        quoted=$(printf '%s' "$dest" | sed "s/'/'\\\\''/g")
        printf "If this copy starts at login, activate it with: '%s' install\n" "$quoted"
    fi
}
monoize_install "$@"
}
