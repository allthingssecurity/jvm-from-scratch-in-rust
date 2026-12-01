#!/bin/sh
# Copy cortado as an earlier chapter left it (git tag TAG) to ~/TAG/code on
# a VM, next to ~/code, for the scripts that compare with that chapter
# (baseline.sh). The files come from git, so no checkout is needed.
# Usage: ./push-tag.sh NAME TAG   (for example ./push-tag.sh jvm1 ch13)
. "$(dirname "$0")/env.sh"
U="usage: push-tag.sh NAME TAG"
NAME=${1:?$U}; TAG=${2:?$U}
cd "$(dirname "$0")/.." || exit 1
git rev-parse -q --verify "refs/tags/$TAG" > /dev/null ||
  { echo "push-tag.sh: no tag $TAG" >&2; exit 1; }
D="~/$TAG/code"
git archive --format=tar.gz "$TAG" cortado |
  gcloud compute ssh "$NAME" --project="$PROJECT" --zone="$ZONE" --quiet \
    --verbosity=error --command="mkdir -p $D && tar -xzf - -m -C $D"
