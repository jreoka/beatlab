#!/usr/bin/env bash
# Publish one platform's build to the rolling "mobile-latest" GitHub Release.
#
#   publish-mobile-release.sh android path/to/Beatlab.apk
#   publish-mobile-release.sh ios path/to/Beatlab.ipa
#
# Each platform replaces only its own file and its own line of the release
# notes, so Android ships even when the iOS build fails or never gets a
# runner, and the last good build of the other platform stays downloadable.
# Needs GH_TOKEN, GH_REPO, GITHUB_SHA and GITHUB_RUN_NUMBER.
set -euo pipefail

platform="$1"
file="$2"
tag="mobile-latest"
short="${GITHUB_SHA::7}"
built="$(date -u +%Y-%m-%d)"

case "$platform" in
  android)
    ext="apk"
    line="- **Beatlab.apk**: Android (Android Auto supported), build ${GITHUB_RUN_NUMBER} from \`${short}\` on ${built}. Sideload it; see mobile/README.md for enabling Android Auto with unknown sources."
    ;;
  ios)
    ext="ipa"
    line="- **Beatlab*.ipa**: iOS (CarPlay), build ${GITHUB_RUN_NUMBER} from \`${short}\` on ${built}. Unsigned unless signing secrets are configured; re-sign with AltStore or Sideloadly to install."
    ;;
  *)
    echo "unknown platform: $platform" >&2
    exit 2
    ;;
esac

if ! gh release view "$tag" >/dev/null 2>&1; then
  gh release create "$tag" --target "$GITHUB_SHA" --title "Beatlab mobile (latest builds)" \
    --notes "Latest Android and iOS builds. Each platform updates on its own, so their builds can differ.

<!-- android -->- **Beatlab.apk**: Android, not built yet.<!-- /android -->
<!-- ios -->- **Beatlab*.ipa**: iOS, not built yet.<!-- /ios -->"
else
  # Keep the tag on the newest published commit.
  gh api -X PATCH "repos/${GH_REPO}/git/refs/tags/${tag}" -f sha="$GITHUB_SHA" -F force=true >/dev/null
fi

# Replace this platform's file (the IPA name differs between signed and unsigned builds).
gh release view "$tag" --json assets --jq ".assets[].name | select(endswith(\".${ext}\"))" |
  while IFS= read -r old; do
    gh release delete-asset "$tag" "$old" --yes
  done
gh release upload "$tag" "$file" --clobber

# Rewrite only this platform's line of the notes, leaving the other platform's as it was.
body="$(gh release view "$tag" --json body --jq .body)"
if ! grep -q "<!-- ${platform} -->" <<<"$body"; then
  # A release made by the old combined job has no markers: start fresh notes.
  body="Latest Android and iOS builds. Each platform updates on its own, so their builds can differ.

<!-- android -->- **Beatlab.apk**: Android, not yet rebuilt since publishing was split.<!-- /android -->
<!-- ios -->- **Beatlab*.ipa**: iOS, not yet rebuilt since publishing was split.<!-- /ios -->"
fi
body="$(PLATFORM="$platform" LINE="$line" perl -0pe 's/<!-- \Q$ENV{PLATFORM}\E -->.*?<!-- \/\Q$ENV{PLATFORM}\E -->/<!-- $ENV{PLATFORM} -->$ENV{LINE}<!-- \/$ENV{PLATFORM} -->/s' <<<"$body")"
gh release edit "$tag" --notes "$body" >/dev/null
echo "Published $platform build ${GITHUB_RUN_NUMBER} ($short) to $tag"
