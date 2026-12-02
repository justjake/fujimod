#!/usr/bin/env bash
# The draft stays private until GitHub reports the digest of every expected asset.
set -euo pipefail
downloads=$1
tag=build-${GITHUB_SHA:?}
repo=${GITHUB_REPOSITORY:?}
manifest=fujimod-packages.json
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 scripts/distribution/manifest.py "$downloads" "$GITHUB_SHA" > "$work/$manifest"
view() {
  gh release view "$tag" --repo "$repo" --json isDraft,targetCommitish,assets
}
verify() {
  jq -e -n --slurpfile release "$work/release.json" --slurpfile manifest "$work/$manifest" \
    --arg file "$manifest" --arg commit "$GITHUB_SHA" --arg digest "$(sha256sum "$work/$manifest" | cut -d' ' -f1)" '
    ($manifest[0].schema == 1 and $manifest[0].commit == $commit) and
    (($manifest[0].assets | map({name, digest: ("sha256:" + .sha256)}) +
        [{name: $file, digest: ("sha256:" + $digest)}] | sort_by(.name)) ==
      ($release[0].assets | map({name,digest}) | sort_by(.name)))' > /dev/null
}

if view > "$work/release.json"; then
  jq -e --arg commit "$GITHUB_SHA" '.targetCommitish == $commit' "$work/release.json" > /dev/null
  if jq -e '.isDraft == false' "$work/release.json" > /dev/null; then
    # A rerun may produce byte-different archives. Check the published set
    # against its original manifest and the required platform/kind matrix.
    mv "$work/$manifest" "$work/expected.json"
    gh release download "$tag" --repo "$repo" --pattern "$manifest" --dir "$work"
    jq -e -s 'map(.assets | map({kind,platform}) | sort_by(.kind,.platform)) | .[0] == .[1]' \
      "$work/expected.json" "$work/$manifest" > /dev/null
    verify
    exit 0
  fi
else
  gh release create "$tag" --repo "$repo" --target "$GITHUB_SHA" --draft --prerelease \
    --latest=false --title "Tool packages for $GITHUB_SHA" --notes "Python, JavaScript and native tools built from $GITHUB_SHA."
fi
gh release upload "$tag" --repo "$repo" --clobber "$downloads"/packages-*/* "$work/$manifest"
view > "$work/release.json"
verify
gh release edit "$tag" --repo "$repo" --draft=false --prerelease --latest=false
