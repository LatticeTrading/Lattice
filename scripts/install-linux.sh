#!/bin/sh
# Installs Lattice for this user from the newest GitHub Release, or updates
# it (the app also updates itself once installed):
#
#   curl -fsSL https://raw.githubusercontent.com/LatticeTrading/Lattice/main/scripts/install-linux.sh | sh
#
# Puts the app in ~/.local/opt/Lattice, links ~/.local/bin/lattice, and adds
# its launcher entry and icon. No root needed, except to install GTK 4 when
# the system lacks it.
#
#   VERSION=0.3.0 sh install-linux.sh    a given release (default: the newest)
#   sh install-linux.sh --uninstall      removes the app (keeps its layouts and
#                                        settings, and the trading keys saved
#                                        with them, in
#                                        ~/.local/share/com.latticetrading.lattice)

set -eu

repo="LatticeTrading/Lattice"
id="com.latticetrading.lattice"
name="Lattice"
command="lattice"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
opt="$HOME/.local/opt"
bin="$HOME/.local/bin"
app="$opt/$name"
entry="$data/applications/$id.desktop"
icon="$data/icons/hicolor/256x256/apps/$id.png"
metainfo="$data/metainfo/$id.metainfo.xml"

say() { printf '%s\n' "$*"; }
fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

refresh() {
  command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database -q "$data/applications" 2>/dev/null || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 &&
    gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
}

if [ "${1:-}" = "--uninstall" ]; then
  rm -rf "$app"
  rm -f "$bin/$command" "$entry" "$icon" "$metainfo"
  refresh
  say "Lattice removed. Its layouts, settings and saved trading keys stay in $data/$id."
  exit 0
fi

[ "$(uname -s)" = Linux ] || fail "this installs the Linux app"
[ "$(uname -m)" = x86_64 ] || fail "releases are built for x86_64 only, not $(uname -m)"
for tool in curl tar gzip sha256sum; do
  command -v "$tool" >/dev/null 2>&1 || fail "$tool is needed"
done

# What the app runs on: GTK 4.14+.
if ! ldconfig -p 2>/dev/null | grep -q 'libgtk-4\.so\.1' &&
  ! ls /usr/lib/libgtk-4.so.1 /usr/lib64/libgtk-4.so.1 /usr/lib/*-linux-gnu/libgtk-4.so.1 2>/dev/null | grep -q .; then
  say "Lattice needs GTK 4 (4.14 or later), which this system lacks."
  . /etc/os-release 2>/dev/null || true
  case " ${ID:-} ${ID_LIKE:-} " in
    *" arch "*) say "Install it with: sudo pacman -S --needed gtk4" ;;
    *" debian "* | *" ubuntu "*) say "Install it with: sudo apt install libgtk-4-1" ;;
    *" fedora "* | *" rhel "*) say "Install it with: sudo dnf install gtk4" ;;
    *" suse "* | *" opensuse "*) say "Install it with: sudo zypper install gtk4" ;;
    *) say "Install it with your package manager." ;;
  esac
  say "Then run this script again."
  exit 1
fi

if [ -n "${VERSION:-}" ]; then
  version="${VERSION#v}"
else
  version=$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest" |
    sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n1)
  [ -n "$version" ] || fail "could not find the newest release of $repo"
fi

# The release's archive: the smaller one where the system reads it, else the
# one the app updates from.
if command -v xz >/dev/null 2>&1; then packed=xz; else packed=gz; fi
archive="$name-$version-linux-x86_64.tar.$packed"
url="${LATTICE_RELEASES:-https://github.com/$repo/releases/download}/v$version"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
say "Downloading Lattice $version"
curl -fL --progress-bar -o "$tmp/$archive" "$url/$archive" || fail "could not download $url/$archive"
curl -fsSL -o "$tmp/SHA256SUMS.txt" "$url/SHA256SUMS.txt" || fail "could not download $url/SHA256SUMS.txt"
(cd "$tmp" && grep "  $archive\$" SHA256SUMS.txt | sha256sum -c - >/dev/null 2>&1) ||
  fail "$archive is not the file the release lists: nothing was installed"
case "$packed" in
  xz) xz -dc "$tmp/$archive" ;;
  gz) gzip -dc "$tmp/$archive" ;;
esac | tar -xf - -C "$tmp"
[ -x "$tmp/$name/$name" ] || fail "the archive holds no $name/$name"

# Replaced whole: nothing of an older version stays beside the new one, and
# a running copy keeps the files it opened.
mkdir -p "$opt" "$bin" "$data/applications" "$(dirname "$icon")" "$(dirname "$metainfo")"
rm -rf "$app.new" "$app.old"
mv "$tmp/$name" "$app.new"
if [ -d "$app" ]; then mv "$app" "$app.old"; fi
mv "$app.new" "$app"
rm -rf "$app.old"

ln -sfn "$app/$name" "$bin/$command"
cp "$app/$id.png" "$icon"
if [ -f "$app/$id.metainfo.xml" ]; then cp "$app/$id.metainfo.xml" "$metainfo"; fi
# Started by its full path: a launcher's PATH may lack ~/.local/bin. %u is the
# lattice:// link it was opened by, if any.
sed -e "s|^Exec=.*|Exec=\"$app/$name\" %u|" \
    -e "/^Name=/a GenericName=Trading Terminal\nComment=Charts, order books and trading across crypto exchanges\nKeywords=trading;crypto;charts;orderbook;perpetuals;" \
    "$app/$id.desktop" > "$entry"
refresh

say "Lattice $version installed: open it from your launcher, or run $command."
case ":$PATH:" in
  *":$bin:"*) ;;
  *) say "(Add $bin to your PATH to run $command from a terminal.)" ;;
esac
