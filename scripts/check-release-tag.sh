#!/usr/bin/env bash
# Validate the tag that triggered the release workflow and print, for
# $GITHUB_OUTPUT: version=<the tag without its leading v> and
# dry_run=<true|false>. The version keeps any suffix (v26.12.0-dryrun.1 gives
# 26.12.0-dryrun.1), so file names and the attestation's tag ref agree exactly.
#
#   check-release-tag.sh <tag>
#
# Versions are CalVer YY.MM.MICRO (sbomify ADR-0002): a two-digit year, the
# month without zero padding (1-12), and a counter within the month from 0.
# The tag must be `v<version>` (a real release) or `v<version>-<suffix>` (a dry
# run, published as a draft prerelease), where <version> equals the workspace
# version in the root Cargo.toml, which every published crate inherits. Both
# kinds must be on master; the workflow checks that. The tag text is checked
# against a strict pattern before it is used anywhere, because it is
# attacker-influenced input.
#
# Exit status: 0 valid, 1 invalid tag, 2 setup error.

set -euo pipefail

die() {
  printf 'check-release-tag: %s\n' "$*" >&2
  exit "${2:-1}"
}

[[ $# -eq 1 ]] || die "usage: check-release-tag.sh <tag>" 2
tag="$1"
ROOT="${LIBTEA_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"

[[ "$tag" =~ ^v([0-9]{2}\.([1-9]|1[0-2])\.(0|[1-9][0-9]*))(-[0-9A-Za-z.]+)?$ ]] ||
  die "tag must be CalVer like v26.12.0 or v26.12.0-dryrun.1 (YY.MM.MICRO, month not zero-padded), got a different shape"
tag_version="${BASH_REMATCH[1]}"
suffix="${BASH_REMATCH[4]:-}"

manifest="$ROOT/Cargo.toml"
[[ -f "$manifest" ]] || die "missing $manifest" 2
# The `version` of [workspace.package]: the first `version = "..."` line after
# that header and before the next table.
workspace_version="$(
  awk '
    /^\[/ { in_pkg = ($0 == "[workspace.package]") ; next }
    in_pkg && /^version = "/ { gsub(/^version = "|"$/, ""); print; exit }
  ' "$manifest"
)"
[[ -n "$workspace_version" ]] || die "no [workspace.package] version in $manifest" 2

for crate in tea-core tea-client tea-cli; do
  grep -qx 'version.workspace = true' "$ROOT/crates/$crate/Cargo.toml" ||
    die "crates/$crate does not inherit the workspace version" 2
done

[[ "$tag_version" == "$workspace_version" ]] ||
  die "tag version $tag_version does not match the workspace version $workspace_version"

if [[ -n "$suffix" ]]; then
  dry_run=true
else
  dry_run=false
fi
printf 'version=%s\n' "${tag#v}"
printf 'dry_run=%s\n' "$dry_run"
