#!/bin/sh
# Install the latest PotatoLang release, or a selected version:
#   curl -fsSL https://raw.githubusercontent.com/devnull37/PotatoLang/main/scripts/install.sh | sh
#   PTL_VERSION=v2.0.0 sh install.sh
set -eu

REPOSITORY_URL="https://github.com/devnull37/PotatoLang"
RELEASE_BASE_URL="${PTL_RELEASE_BASE_URL:-}"
VERSION="${PTL_VERSION:-latest}"
INSTALL_ROOT="${PTL_INSTALL_ROOT:-${HOME}/.local/opt/potatolang}"
BIN_DIR="${PTL_BIN_DIR:-${HOME}/.local/bin}"
TMP_PARENT="${PTL_TMPDIR:-${TMPDIR:-/tmp}}"

fail() {
  printf 'potato installer: %s\n' "$*" >&2
  exit 1
}

case "$(uname -s)" in
  Linux)
    linux_musl=0
    if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
      linux_musl=1
    fi
    # the glibc programs need 2.35 or newer; the static one runs on every x86-64 Linux
    old_glibc=0
    glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}') || glibc=""
    case "$glibc" in
      2.[0-9]|2.[0-9].*|2.[12][0-9]*|2.3[0-4]*) old_glibc=1 ;;
    esac
    case "$(uname -m)" in
      x86_64|amd64)
        target="x86_64-unknown-linux-gnu"
        if [ "$linux_musl" -eq 1 ] || [ "$old_glibc" -eq 1 ]; then
          target="x86_64-unknown-linux-musl"
        fi
        ;;
      aarch64|arm64)
        [ "$linux_musl" -eq 0 ] || fail "Linux ARM64 musl is not a release target yet"
        [ "$old_glibc" -eq 0 ] || fail "the Linux ARM64 release needs glibc 2.35 or newer; this system has $glibc"
        target="aarch64-unknown-linux-gnu"
        ;;
      *) fail "unsupported Linux architecture: $(uname -m)" ;;
    esac
    ;;
  Darwin)
    case "$(uname -m)" in
      x86_64|amd64) target="x86_64-apple-darwin" ;;
      arm64|aarch64) target="aarch64-apple-darwin" ;;
      *) fail "unsupported macOS architecture: $(uname -m)" ;;
    esac
    ;;
  *) fail "this installer supports Linux and macOS; download another platform's archive from ${REPOSITORY_URL}/releases" ;;
esac

if [ -n "$RELEASE_BASE_URL" ]; then
  case "$VERSION" in
    latest) fail "set PTL_VERSION when using PTL_RELEASE_BASE_URL" ;;
  esac
else
  case "$VERSION" in
    latest)
      latest_url=$(curl -fsSL -o /dev/null -w '%{url_effective}' "${REPOSITORY_URL}/releases/latest") || fail "could not resolve the latest release"
      VERSION=${latest_url##*/}
      ;;
  esac
fi

case "$VERSION" in
  [0-9]*) VERSION="v${VERSION}" ;;
  v[0-9]*) ;;
  *) fail "invalid release version: $VERSION" ;;
esac
case "$VERSION" in
  *[!A-Za-z0-9.+_-]*) fail "invalid release version: $VERSION" ;;
esac

archive="potato-${VERSION}-${target}.tar.gz"
if [ -z "$RELEASE_BASE_URL" ]; then
  RELEASE_BASE_URL="${REPOSITORY_URL}/releases/download/${VERSION}"
fi
assets_url=${RELEASE_BASE_URL%/}
install_version=${VERSION#v}

command -v curl >/dev/null 2>&1 || fail "curl is required"
if command -v sha256sum >/dev/null 2>&1; then
  checksum() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
  checksum() { shasum -a 256 "$1" | awk '{print $1}'; }
else
  fail "sha256sum or shasum is required to verify the downloaded archive"
fi

mkdir -p "$TMP_PARENT" || fail "cannot create temporary directory parent: $TMP_PARENT"
tmp=$(mktemp -d "${TMP_PARENT%/}/potato-install.XXXXXX") || fail "cannot create a temporary directory"
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM

printf 'Downloading PotatoLang %s for %s...\n' "$VERSION" "$target"
curl -fL --retry 2 --connect-timeout 20 "${assets_url}/${archive}" -o "$tmp/$archive" || fail "archive download failed"
curl -fL --retry 2 --connect-timeout 20 "${assets_url}/SHA256SUMS" -o "$tmp/SHA256SUMS" || fail "checksum download failed"

expected=$(awk -v file="$archive" '$2 == file || $2 == "*" file { print $1; exit }' "$tmp/SHA256SUMS")
[ -n "$expected" ] || fail "${archive} is not listed in SHA256SUMS"
actual=$(checksum "$tmp/$archive")
[ "$actual" = "$expected" ] || fail "SHA-256 mismatch for ${archive}"
printf 'SHA-256 verified.\n'

mkdir "$tmp/unpacked"
tar -xzf "$tmp/$archive" -C "$tmp/unpacked" || fail "could not unpack ${archive}"
bundle="$tmp/unpacked/potato-${VERSION}-${target}"
[ -x "$bundle/potato" ] || fail "archive is missing its potato executable"
[ -s "$bundle/libpotatolang.a" ] || fail "archive is missing the AOT compiler runtime"
found_runtime=0
for runtime in "$bundle"/deps/libptl_rt*.a; do
  if [ -s "$runtime" ]; then
    found_runtime=1
  fi
done
[ "$found_runtime" -eq 1 ] || fail "archive is missing the ptl_rt static runtime"

destination="${INSTALL_ROOT%/}/${install_version}/${target}"
mkdir -p "$(dirname "$destination")" "$BIN_DIR" || fail "cannot create install directories"
link="$BIN_DIR/potato"
if [ -e "$link" ] && [ ! -L "$link" ]; then
  fail "${link} already exists and is not a symlink; move it before installing"
fi
if [ -e "$destination" ] || [ -L "$destination" ]; then
  rm -rf "$destination"
fi
mkdir "$destination"
cp -Rp "$bundle/." "$destination/"

link_tmp="$BIN_DIR/.potato-link.$$"
rm -f "$link_tmp"
ln -s "$destination/potato" "$link_tmp"
mv -f "$link_tmp" "$link"

printf '\nInstalled PotatoLang %s (%s).\n' "$install_version" "$target"
case ":${PATH}:" in
  *":${BIN_DIR}:"*) printf 'Run: potato --version\n' ;;
  *) printf 'Add this to your shell profile, then open a new terminal:\n  export PATH="%s:$PATH"\n' "$BIN_DIR" ;;
esac
printf 'Next: potato new demo && cd demo && potato run main.ptl\n'
