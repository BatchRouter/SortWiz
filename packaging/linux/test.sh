#!/usr/bin/env bash
# Checks the Linux files. It installs packages, so run it only on a computer for tests.
#   bash packaging/linux/test.sh <version> <x64|arm64> <folder with the files>
set -euo pipefail
version=$1 arch=$2 files=$(realpath "$3")
root=$(cd -- "$(dirname -- "$0")/../.." && pwd)
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
icon=/usr/share/icons/hicolor/scalable/apps/com.batchrouter.SortWiz.svg

installed() {
    [[ "$(/usr/bin/sortwiz --version)" == "sortwiz $version" ]]
    desktop-file-validate /usr/share/applications/com.batchrouter.SortWiz.desktop
    cmp "$root/assets/sortwiz.svg" "$icon"
    test -s /usr/share/doc/sortwiz/THIRD-PARTY-NOTICES.txt
}

bash "$root/packaging/linux/test-appimage.sh" "$files/sortwiz-linux-$arch.AppImage" sortwiz \
    "sortwiz $version" '^SortWiz$'

sudo apt-get install -y --no-install-recommends "$files/sortwiz-linux-$arch.deb"
installed
sudo dpkg -r sortwiz
test ! -e "$icon"

# Ubuntu does not keep its own libraries in rpm's list.
sudo rpm -i --nodeps "$files/sortwiz-linux-$arch.rpm"
installed
sudo rpm -e sortwiz
test ! -e "$icon"

bash "$root/packaging/test-install.sh" "$version" "$files" "sortwiz-linux-$arch.tar.gz"
