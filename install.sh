#!/bin/sh
# Installs SortWiz for this account on Linux or macOS.
#   curl -fsSL https://github.com/BatchRouter/SortWiz/releases/latest/download/install.sh | sh
#   sh install.sh [--version vX.Y.Z]
set -eu

# The shell reads all of this before it runs a line, so half a download does nothing.
main() {
    fail() {
        printf 'SortWiz: %s\n' "$*" >&2
        exit 1
    }

    base=https://github.com/BatchRouter/SortWiz/releases
    source=$base/latest/download
    usage='Usage: sh install.sh [--version vX.Y.Z]'
    case "$#:${1:-}" in
        0:) ;;
        1:--help) printf '%s\n' "$usage"; exit 0 ;;
        2:--version)
            printf '%s\n' "$2" | grep -Eqx 'v[0-9]+\.[0-9]+\.[0-9]+' || fail 'Write the version like v0.1.0.'
            source=$base/download/$2
            ;;
        *) fail "$usage" ;;
    esac

    system=$(uname -s)
    case "$system:$(uname -m)" in
        Linux:x86_64) file=sortwiz-linux-x64.tar.gz ;;
        Linux:aarch64 | Linux:arm64) file=sortwiz-linux-arm64.tar.gz ;;
        Darwin:arm64) file=sortwiz-macos-apple-silicon.tar.gz ;;
        Darwin:x86_64) file=sortwiz-macos-intel.tar.gz ;;
        *) fail 'SortWiz runs on 64-bit Linux and macOS computers with an Intel, AMD or ARM processor.' ;;
    esac
    case "${HOME:-}" in /*) ;; *) fail 'HOME must be the full path of your home folder.' ;; esac

    scratch=$(mktemp -d)
    trap 'rm -rf -- "$scratch"' 0
    trap 'exit 1' HUP INT TERM
    download() {
        curl --disable --proto '=https' --proto-redir '=https' --retry 3 -fLsS "$source/$1" -o "$scratch/$1" ||
            fail "Could not download $1."
    }
    download SHA256SUMS
    download "$file"
    expected=$(awk -v file="$file" '$2 == file { print $1 }' "$scratch/SHA256SUMS")
    if command -v sha256sum >/dev/null 2>&1; then
        actual=$(sha256sum < "$scratch/$file")
    else
        actual=$(shasum -a 256 < "$scratch/$file")
    fi
    if [ -z "$expected" ] || [ "$expected" != "${actual%% *}" ]; then
        fail 'The download is damaged. Nothing was installed.'
    fi
    mkdir "$scratch/kit"
    tar -xzf "$scratch/$file" -C "$scratch/kit"

    if [ "$system" = Darwin ]; then
        app=$HOME/Applications/SortWiz.app
        program=$app/Contents/MacOS/sortwiz
        mkdir -p "$HOME/Applications"
        new=$HOME/Applications/.sortwiz-$$
        rm -rf -- "$new"
        # On the same disk first, so that the last step cannot stop halfway.
        ditto "$scratch/kit/SortWiz.app" "$new" || { rm -rf -- "$new"; fail 'There is no room for SortWiz.'; }
        rm -rf -- "$app"
        mv "$new" "$app"
    else
        name=com.batchrouter.SortWiz
        program=$HOME/.local/bin/sortwiz
        data=${XDG_DATA_HOME:-$HOME/.local/share}
        if [ -e "$program" ] && ! "$program" --version 2>/dev/null | grep -q '^sortwiz '; then
            fail "Another program is already at $program."
        fi
        mkdir -p "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/scalable/apps" "$data/doc/sortwiz"
        install -m 755 "$scratch/kit/sortwiz" "$program.new"
        mv "$program.new" "$program"
        install -m 644 "$scratch/kit/$name.svg" "$data/icons/hicolor/scalable/apps/"
        # The menu does not always search ~/.local/bin, so the entry has the full
        # path. Its value is read twice, so special characters are escaped twice.
        escaped=$(printf '%s' "$program" | sed -e 's/[\\"$`]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')
        EXEC="\"$escaped\"" awk '/^Exec=/ { print "Exec=" ENVIRON["EXEC"]; next } { print }' \
            "$scratch/kit/$name.desktop" > "$data/applications/$name.desktop"
        for document in LICENSE NOTICE README.md THIRD-PARTY-NOTICES.txt RUST-COPYRIGHT.html; do
            install -m 644 "$scratch/kit/$document" "$data/doc/sortwiz/"
        done
        update-desktop-database "$data/applications" >/dev/null 2>&1 || true
    fi

    printf 'SortWiz %s is installed. You find it in your apps.\n' "$("$program" --version | cut -d ' ' -f 2)"
}

main "$@"
