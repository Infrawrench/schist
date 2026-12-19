#!/usr/bin/env bash
# Build an AppImage. Requires `appimagetool` on PATH (or set APPIMAGETOOL).
# The native packages -- .deb, .rpm, .pkg.tar.zst -- are packages.sh's job;
# both ship the same tree, staged by payload.sh.
set -euo pipefail

# shellcheck source=packaging/linux/payload.sh
source "$(dirname "$0")/payload.sh"
root="$payload_root"
# Scratch, not a deliverable: dist/ is uploaded wholesale by CI, and an
# AppDir in there collides with the real artifacts on the release.
appdir="$root/target/Schist.AppDir"
tool="${APPIMAGETOOL:-appimagetool}"

cargo build --release -p schist-app

rm -rf "$appdir"
stage_payload "$appdir"

# Ship glibc with its own loader. Mixing the build host's libc with an
# older system loader can fail before Schist reaches main.
loader="$(LC_ALL=C readelf -lW "$appdir/usr/bin/schist" | sed -n 's/.*Requesting program interpreter: \([^]]*\)].*/\1/p')"
[[ -x "$loader" ]] || { echo "Missing ELF interpreter: $loader" >&2; exit 1; }
install -Dm755 "$loader" "$appdir/usr/lib/$(basename "$loader")"
if [[ -f /usr/share/doc/libc6/copyright ]]; then
    install -Dm644 /usr/share/doc/libc6/copyright "$appdir/usr/share/licenses/glibc/copyright"
    install -Dm644 /usr/share/common-licenses/LGPL-2.1 "$appdir/usr/share/common-licenses/LGPL-2.1"
fi

# --list resolves transitive dependencies and fails for missing libraries.
# Install under the requested SONAME, even if the resolved file is versioned.
copy_elf_closure() {
    local deps soname arrow source
    deps="$(LC_ALL=C "$loader" --list "$1")" || exit 1
    while read -r soname arrow source _; do
        [[ "$arrow" == "=>" ]] || continue
        [[ -f "$appdir/usr/lib/$soname" ]] && continue
        install -Dm755 "$source" "$appdir/usr/lib/$soname" || exit 1
    done <<< "$deps"
}

copy_elf_closure "$appdir/usr/bin/schist"
# Camera and I/O drivers live in separate versioned trees on upstream and
# distro installs. Preserve each layout and point libgphoto2 at the directory
# containing the actual modules, not a guessed camlibs/iolibs subdirectory.
bundle_gphoto_modules() {
    local package="$1" tree="$2" source version directory
    source="$(pkg-config --variable=libdir "$package")/$tree"
    [[ -d "$source" ]] || { echo "Missing camera modules: $source" >&2; exit 1; }
    cp -a "$source" "$appdir/usr/lib/$tree"
    directory=""
    for version in "$appdir/usr/lib/$tree"/*; do
        [[ -d "$version" ]] || continue
        if compgen -G "$version/*.so" >/dev/null; then directory="$version"; fi
    done
    [[ -n "$directory" ]] || { echo "No modules in $source" >&2; exit 1; }
    while IFS= read -r -d '' module; do
        copy_elf_closure "$module"
    done < <(find "$appdir/usr/lib/$tree" -type f -name '*.so' -print0)
    basename "$directory"
}
cam_version="$(bundle_gphoto_modules libgphoto2 libgphoto2)"
io_version="$(bundle_gphoto_modules libgphoto2_port libgphoto2_port)"
for copyright in /usr/share/doc/libgphoto2-6*/copyright \
                 /usr/share/doc/libgphoto2-port12*/copyright; do
    [[ -f "$copyright" ]] || continue
    install -Dm644 "$copyright" \
        "$appdir/usr/share/licenses/libgphoto2/$(basename "$(dirname "$copyright")").txt"
done

# appimagetool reads the desktop entry from the AppDir root and looks the
# icon up there by its Icon= key, so both are duplicated out of usr/.
cp "$appdir/usr/share/applications/schist.desktop" "$appdir/schist.desktop"
cp "$appdir/usr/share/icons/hicolor/256x256/apps/com.infrawrench.schist.png" \
   "$appdir/com.infrawrench.schist.png"

cat > "$appdir/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
# Keep bundled glibc out of the environment of child processes.
export APPDIR="$HERE"
export CAMLIBS="$HERE/usr/lib/libgphoto2/__CAM_VERSION__"
export IOLIBS="$HERE/usr/lib/libgphoto2_port/__IO_VERSION__"
exec "$HERE/usr/lib/__LOADER__" --library-path "$HERE/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
    "$HERE/usr/bin/schist" "$@"
RUN
sed -i -e "s/__LOADER__/$(basename "$loader")/g" \
    -e "s/__CAM_VERSION__/$cam_version/g" -e "s/__IO_VERSION__/$io_version/g" "$appdir/AppRun"
chmod +x "$appdir/AppRun"

out="$root/dist/Schist-$(uname -m).AppImage"
if command -v "$tool" >/dev/null 2>&1; then
    "$tool" "$appdir" "$out"
    echo "built $out"
else
    echo "appimagetool not found; the AppDir is ready at $appdir" >&2
fi
