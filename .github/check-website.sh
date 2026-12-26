# What only this website needs: its links to the files of the release.
set -eu
grep -Fq /sortwiz-windows-x64.zip "$SITE/index.html"
grep -Fq /SHA256SUMS "$SITE/index.html"
