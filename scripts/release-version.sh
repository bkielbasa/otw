#!/usr/bin/env bash
# The versions a release build carries, for .github/workflows/release.yml:
# writes tag, version and app_center to $GITHUB_OUTPUT (and prints them).
#
# usage: scripts/release-version.sh [RELEASE_TAG]
# With the release's tag (a published release), that tag. Without one (a
# build by hand), a development version: the last release and the commits
# since ("v0.2.0+dev.15.gabc1234"), never offered that release again.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

tag="${1:-}"
if [[ -z "$tag" ]]; then
  tag="$(git describe --tags --long --match 'v[0-9]*' | sed -E 's/^(v[0-9.]+)-([0-9]+)-(g[0-9a-f]+)$/\1+dev.\2.\3/')"
  [[ "$tag" == *+dev.* ]] || tag="v$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)+dev"
fi
app_center="$(sed -n 's/^version = "\(.*\)"/\1/p' apps/app-center/Cargo.toml | head -1)"
# A development build's App Center is one too, with the kernel's build
# metadata (#1782): "0.1.0+dev.15.gabc1234" is newer than 0.1.0 and than
# the builds before it, so an update repository offers it.
if [[ "$tag" == *+dev.* ]]; then
  app_center="$app_center+${tag#*+}"
fi
{
  echo "tag=$tag"
  echo "version=${tag#v}"
  echo "app_center=$app_center"
} >> "${GITHUB_OUTPUT:-/dev/stdout}"
echo "OTW $tag (kernel ${tag#v}), App Center $app_center"
