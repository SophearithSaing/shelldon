#!/usr/bin/env bash
set -euo pipefail
umask 022

die() { printf 'build.sh: %s\n' "$*" >&2; exit 1; }

[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] ||
    die "Linux x86_64 is required"
[[ $(dpkg --print-architecture) == amd64 ]] ||
    die "an amd64 Debian/Ubuntu build environment is required"

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
dist="$PWD/target/dist"
[[ ! -L target && ! -L target/dist ]] || die "target and target/dist must not be symlinks"
mkdir -p -- "$dist"

stage=$(mktemp -d -- "$dist/.shelldon.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
mkdir -- "$stage/home"

# Use Cargo's artifact path (also works with a custom Cargo target directory).
# Set CARGO_NET_OFFLINE=true to use only cached dependencies.
binary=$(cargo build --release --locked --message-format=json-render-diagnostics |
    perl -MJSON::PP -ne '
        my $msg = decode_json($_);
        print "$msg->{executable}\n"
            if $msg->{reason} eq "compiler-artifact" && $msg->{executable}
                && $msg->{target}{name} eq "shelldon";
    ')
[[ -x "$binary" ]] || die "could not locate the release executable"
elf=$(LC_ALL=C readelf -h -- "$binary")
[[ $elf =~ Machine:[[:space:]]+Advanced[[:space:]]Micro[[:space:]]Devices[[:space:]]X86-64 ]] ||
    die "release executable is not x86_64 ELF"

reported=$(cd -- "$stage/home" && env -i PATH=/usr/bin:/bin HOME="$PWD" timeout 10 "$binary" --version) ||
    die "could not read the release executable's version"
[[ $reported =~ ^shelldon[[:space:]]([0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.+-]+)?)$ ]] ||
    die "unexpected --version output: $reported"
version=${BASH_REMATCH[1]}
notes="docs/releases/$version.md"
[[ -f "$notes" ]] || die "missing release notes: $notes"

deb="shelldon_${version}_amd64.deb"
portable="shelldon-${version}-linux-x86_64"
archive="$portable.tar.gz"
outputs=("$deb" "$archive" RELEASE-NOTES.md SHA256SUMS)
for file in "${outputs[@]}"; do
    [[ ! -e "$dist/$file" && ! -L "$dist/$file" ]] ||
        die "refusing to replace $dist/$file; move existing release files before rebuilding"
done

assets=shelldon-handoff/source
pkg="$stage/debian/shelldon"
doc="$pkg/usr/share/doc/shelldon"
tarroot="$stage/$portable"
install -d "$pkg/DEBIAN" "$pkg/usr/bin" "$pkg/usr/share/applications" \
    "$pkg/usr/share/icons/hicolor/scalable/apps" "$doc/licenses" "$tarroot/licenses"
install -m 755 "$binary" "$tarroot/shelldon"
install -m 644 README.md "$tarroot/"
install -m 644 "$notes" "$tarroot/RELEASE-NOTES.md"
install -m 644 "$assets"/assets/fonts/*-LICENSE.txt packaging/linux/LICENSE-LUCIDE "$tarroot/licenses/"
install -m 644 "$assets/assets/material/LICENSE" "$tarroot/licenses/Material-LICENSE.txt"

install -m 755 "$tarroot/shelldon" "$pkg/usr/bin/shelldon"
install -m 644 packaging/linux/shelldon.desktop "$pkg/usr/share/applications/"
install -m 644 "$assets/design-system/brand/app-icon.svg" "$pkg/usr/share/icons/hicolor/scalable/apps/shelldon.svg"
install -m 644 "$tarroot/README.md" "$tarroot/RELEASE-NOTES.md" "$doc/"
install -m 644 "$tarroot"/licenses/* "$doc/licenses/"

# dpkg-shlibdeps requires a source control file and a staged program.
printf 'Source: shelldon\n\nPackage: shelldon\nArchitecture: amd64\n' > "$stage/debian/control"
shlibs=$(cd -- "$stage" && dpkg-shlibdeps -O debian/shelldon/usr/bin/shelldon)
[[ $shlibs == shlibs:Depends=?* ]] || die "could not determine linked library dependencies"
installed_size=$(du -sk --apparent-size "$pkg/usr" | cut -f 1)

# GPUI and wgpu load the Wayland client, Wayland EGL, EGL and Vulkan at runtime.
cat > "$pkg/DEBIAN/control" <<EOF
Package: shelldon
Version: $version
Section: devel
Priority: optional
Architecture: amd64
Maintainer: Shelldon Local Packaging <shelldon@localhost>
Installed-Size: $installed_size
Depends: ${shlibs#shlibs:Depends=}, ca-certificates, git, gh, libwayland-client0 (>= 1.20.0), libwayland-egl1 (>= 1.15.0), libegl1, libvulkan1
Description: Desktop app for understanding GitHub pull requests
 Browse diffs, track what you understand, and optionally use an AI agent to
 ask questions or explore groups of related changes.
EOF

dpkg-deb --root-owner-group --build "$pkg" "$stage/$deb"
tar --owner=0 --group=0 --numeric-owner --sort=name -czf "$stage/$archive" -C "$stage" "$portable"
install -m 644 "$tarroot/RELEASE-NOTES.md" "$stage/RELEASE-NOTES.md"
(cd -- "$stage" && sha256sum -- "$deb" "$archive" > SHA256SUMS)

# Link the completed files without clobbering any existing destination.
for file in "${outputs[@]}"; do
    ln -T -- "$stage/$file" "$dist/$file"
    printf '%s\n' "$dist/$file"
done
