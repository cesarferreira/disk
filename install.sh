#!/bin/sh
# Installs disk: downloads the prebuilt binary for this machine from the latest GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/cesarferreira/disk/main/install.sh | sh
#
# DISK_VERSION picks a release (such as v0.1.0) and DISK_INSTALL_DIR the folder (~/.local/bin).
set -eu

repo="cesarferreira/disk"
dir="${DISK_INSTALL_DIR:-$HOME/.local/bin}"
version="${DISK_VERSION:-latest}"

die() {
  echo "disk: $*" >&2
  exit 1
}

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=darwin ;;
  *) die "no prebuilt binary for $(uname -s): build it from source, see https://github.com/$repo#install" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x64 ;;
  arm64 | aarch64) arch=arm64 ;;
  *) die "no prebuilt binary for $(uname -m): build it from source, see https://github.com/$repo#install" ;;
esac
target="$os-$arch"
[ "$target" != darwin-x64 ] || die "no prebuilt binary for Intel Macs: build it from source, see https://github.com/$repo#install"

if [ "$version" = latest ]; then
  url="https://github.com/$repo/releases/latest/download/disk-$target.tar.gz"
else
  url="https://github.com/$repo/releases/download/$version/disk-$target.tar.gz"
fi

command -v curl >/dev/null || die "needs curl"
command -v tar >/dev/null || die "needs tar"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

echo "downloading disk ($version, $target)"
curl -fsSL "$url" -o "$tmp/disk.tar.gz" || die "couldn't download $url"
tar -xzf "$tmp/disk.tar.gz" -C "$tmp"
mkdir -p "$dir"
install -m 755 "$tmp/disk" "$dir/disk"
echo "installed $dir/disk"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "add $dir to your PATH to run it as \`disk\`" ;;
esac
