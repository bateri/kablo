#!/bin/sh
# The maintainer's half of a release built on GitHub (.github/workflows/dist.yml),
# run on the Mac that signs the release (`make dist-ci`, `make dist-fetch`):
#
#   dist-ci.sh release <version> <dir>
#       push HEAD to release/v<version>, which starts the workflow; wait for its
#       run of HEAD; take the run's files into <dir>
#   dist-ci.sh fetch <version> <dir> [<commit>]
#       take the files of the newest green run of the commit (HEAD) on
#       release/v<version> into <dir>
#
# A file is taken only when its attestation says that this repository's
# workflow, at that very commit, built it on GitHub's own runners from that
# commit on the release branch: a run of another commit, another branch, a fork
# or a self-hosted runner does not pass. <dir> is emptied first, so a refusal
# leaves no file in it. Nothing here signs, tags or publishes: the Makefile
# finishes the files with tools/dist.sh after it.
set -eu

fail() {
    echo "dist-ci: $*" >&2
    exit 1
}

[ $# -ge 3 ] || fail "usage: dist-ci.sh release|fetch <version> <dir> [<commit>]"
mode=$1
version=$2
out=$3
workflow=.github/workflows/dist.yml
branch=release/v$version

command -v gh >/dev/null 2>&1 || fail "gh is missing"
gh auth status >/dev/null 2>&1 || fail "gh is not logged in (gh auth login)"
# The repository on GitHub that origin is.
address=$(git remote get-url origin)
repo=$(printf '%s\n' "$address" |
    sed -n -E 's#^(https://github\.com/|git@github\.com:|ssh://git@github\.com/)([^/]+/[^/]+)$#\2#p' |
    sed 's/\.git$//')
[ -n "$repo" ] || fail "origin ($address) is not a repository on GitHub"

rm -rf "$out"
case $mode in
    release)
        [ $# -eq 3 ] || fail "release takes no commit: it is HEAD"
        [ -z "$(git status --porcelain)" ] || fail "the working tree is not clean: a release is built from a commit"
        commit=$(git rev-parse HEAD)
        if [ "$(git ls-remote origin "refs/heads/$branch" | cut -f1)" = "$commit" ]; then
            fail "$branch is at $commit already, and a push of it starts nothing: take the files of its green run (make dist-fetch), or run it again (gh run rerun <id> -R $repo)"
        fi
        git push -q origin "+HEAD:refs/heads/$branch"
        echo "dist-ci: $commit pushed to $branch; waiting for its run of $workflow"
        id=""
        tries=0
        until [ -n "$id" ]; do
            id=$(gh run list -R "$repo" --workflow dist.yml --commit "$commit" --branch "$branch" --event push \
                --limit 1 --json databaseId --jq '.[0].databaseId // empty')
            [ -n "$id" ] && break
            tries=$((tries + 1))
            [ "$tries" -lt 60 ] || fail "no run of $workflow started for $commit on $branch in five minutes"
            sleep 5
        done
        echo "dist-ci: run $id — https://github.com/$repo/actions/runs/$id"
        gh run watch "$id" -R "$repo" --exit-status >/dev/null ||
            fail "the run $id did not finish green: gh run view $id -R $repo --log-failed"
        ;;
    fetch)
        [ $# -le 4 ] || fail "fetch takes one commit at most"
        commit=$(git rev-parse --verify "${4:-HEAD}^{commit}")
        id=$(gh run list -R "$repo" --workflow dist.yml --commit "$commit" --branch "$branch" --status success \
            --limit 1 --json databaseId --jq '.[0].databaseId // empty')
        [ -n "$id" ] || fail "$repo has no green run of $workflow on $commit on $branch"
        ;;
    *) fail "no mode '$mode' (release or fetch)" ;;
esac

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
gh run download "$id" -R "$repo" -n release-files -D "$scratch"
mkdir "$scratch/files"
tar -xf "$scratch/release-files.tar" -C "$scratch/files"
for file in "$scratch"/files/*; do
    name=$(basename "$file")
    [ -f "$file" ] && [ ! -L "$file" ] || fail "$name in the run's files is not a plain file"
    gh attestation verify "$file" -R "$repo" \
        --signer-workflow "github.com/$repo/$workflow" --signer-digest "$commit" \
        --source-digest "$commit" --source-ref "refs/heads/$branch" \
        --deny-self-hosted-runners >/dev/null ||
        fail "$name: its attestation does not say $workflow built it from $commit on $branch"
    echo "dist-ci: $name: built by $workflow from $commit on $branch"
done
mkdir -p "$out"
cp -p "$scratch"/files/* "$out"/
echo "dist-ci: the $(ls "$out" | wc -l | tr -d ' ') files of run $id are in $out"
