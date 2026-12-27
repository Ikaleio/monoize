# syntax=docker/dockerfile:1.7
#
# Runtime image. The workflow copies one static musl Linux executable
# into this context as ./monoize (CI-B4 through CI-B6).

FROM debian:13-slim@sha256:353279db7fe205451ab3aaf24621c31ce51c344b72fc8a1e9e8003dc03833747

ARG VERSION=dev
ARG REVISION=unknown

LABEL org.opencontainers.image.title="Monoize" \
      org.opencontainers.image.description="Self-hosted AI API gateway with protocol conversion and multi-provider routing" \
      org.opencontainers.image.source="https://github.com/Ikaleio/monoize" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}"

# Existing SQLite volumes belong to the Ubuntu image's UID and GID.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl util-linux \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 999 monoize \
    && useradd --system --uid 999 --gid monoize --home-dir /app --shell /usr/sbin/nologin monoize \
    && install --directory --owner monoize --group monoize /app/data

COPY --chmod=0755 <<'EOF' /usr/local/bin/monoize-entrypoint
#!/bin/sh
set -eu

# Only the image's bootstrap identity initializes mounts. Honor Docker user overrides.
uid=$(id -u)
gid=$(id -g)
if [ "$uid:$gid" != 0:999 ]; then
    exec /usr/local/bin/monoize "$@"
fi

export HOME=/app
if ! setpriv --reuid=monoize sh -c '[ -w /app/data ] && [ -x /app/data ]'; then
    # Never take ownership of a populated host directory, even if it only has dotfiles.
    if [ -z "$(find /app/data -maxdepth 0 -type d -empty -print)" ] || ! chown monoize:monoize /app/data; then
        echo 'Monoize cannot write to /app/data as 999:999. Grant access or set --user UID:GID to match the existing data.' >&2
    fi
fi

# Keep the primary GID and any supplementary groups supplied with --group-add.
exec setpriv --reuid=monoize --no-new-privs /usr/local/bin/monoize "$@"
EOF

COPY --chmod=0755 monoize /usr/local/bin/monoize

USER 0:999
WORKDIR /app

VOLUME ["/app/data"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl --fail --silent --show-error http://127.0.0.1:8080/health >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/monoize-entrypoint"]
CMD ["serve"]
