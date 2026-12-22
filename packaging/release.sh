#!/bin/sh
# Versions are whole numbers: v1, v2, v3. See "Versions and releases" in
# CONTRIBUTING.md.
#
#   packaging/release.sh cut "What people can do now."
#       take the next version: bump, commit, push main. Only once CI has
#       passed on the commit (push it first). Will tags it later with the
#       Tag versions button (.github/workflows/release.yml).
#   packaging/release.sh untagged   # versions to tag, each with its commit
#   packaging/release.sh newest     # the newest version that has a tag
#   packaging/release.sh check v1   # the tag is this checkout's version
#   packaging/release.sh notes v1   # the release notes
set -eu
cd "$(dirname "$0")/.."
SPEC=packaging/rpm/virt-oxide.spec
META=packaging/io.github.justawhitebloodcell.VirtOxide.metainfo.xml

fail() {
    echo "$1" >&2
    exit 1
}

current() {
    sed -n 's/^version = "\([0-9]*\)\.0\.0".*/\1/p' Cargo.toml | head -n1
}

# This version's section of the changelog.
changes() {
    awk -v v="v$1" '
        /^## / { on = ($2 == v); next }
        on { if (!started && $0 == "") next; started = 1; print }
    ' CHANGELOG.md
}

check() {
    [ "$(current)" = "$1" ] || fail "Cargo.toml is version $(current), not $1"
    rpm=$(sed -n 's/^Version: *//p' "$SPEC")
    [ "$rpm" = "$1" ] || fail "$SPEC is version $rpm, not $1"
    grep -qF "<release version=\"$1\"" "$META" || fail "$META has no release $1"
    [ -n "$(changes "$1")" ] || fail "CHANGELOG.md has no section for v$1"
}

# Adds the lines of file $2 to file $3, before ("i") or after ("a") the
# first line that matches $1.
insert() {
    awk -v pat="$1" -v new="$2" -v where="$4" '
        function add(  l) { while ((getline l < new) > 0) print l }
        !done && $0 ~ pat { done = 1; if (where == "i") add(); print; if (where == "a") add(); next }
        { print }
    ' "$3" >"$tmp/out"
    cat "$tmp/out" >"$3"
}

# Only the newest tagged version gets a release: tags pushed for older ones
# (the button tags every version that has none) are just tags.
newest() {
    n=$(git tag -l 'v[0-9]*' | grep -E '^v[0-9]+$' | sed 's/^v//' | sort -n | tail -n1)
    [ -z "$n" ] || echo "v$n"
}

# "v<number> <commit>" for every version after the newest tag. The current
# version is tagged where the checkout is, so a release has the fixes made
# since it was cut; earlier ones where they were cut. Versions older than the
# newest tag are left untagged for good.
untagged() {
    now=$(current)
    last=$(newest)
    n=$((${last#v} + 1))
    while [ "$n" -le "$now" ]; do
        if ! git rev-parse -q --verify "refs/tags/v$n" >/dev/null; then
            if [ "$n" = "$now" ]; then
                at=$(git rev-parse HEAD)
            else
                at=$(git log --reverse --format=%H -G"^version = \"$n\\.0\\.0\"" -- Cargo.toml | head -n1)
            fi
            [ -z "$at" ] || echo "v$n $at"
        fi
        n=$((n + 1))
    done
}

# A version is numbered only once GitHub's CI (the real hosts and real
# sessions included) has passed on the commit it numbers.
ci_passed() {
    sha=$1
    repo=$(git remote get-url origin | sed -E 's#^.*github\.com[:/]##; s#\.git$##')
    runs=$(${GH:-gh} api "repos/$repo/actions/runs?head_sha=$sha&per_page=100" \
        --jq '.workflow_runs[] | select(.name == "CI") | "\(.status) \(.conclusion)"') ||
        fail "Could not ask GitHub about CI on $sha."
    case $runs in
    *"completed success"*) return 0 ;;
    "") fail "CI hasn't run on $sha. Push it (git push origin HEAD:main), wait for CI to pass, then run this again." ;;
    *"completed "*) case $runs in
        *in_progress* | *queued* | *waiting* | *pending* | *requested*) ;;
        *) fail "CI failed on $sha: fix it, push, and run this again once CI passes." ;;
        esac ;;
    esac
    fail "CI is still running on $sha: run this again once it passes."
}

cut_version() {
    what=$1
    [ -z "$(git status --porcelain)" ] || fail "Commit your changes first."
    git fetch -q --tags origin main
    git merge-base --is-ancestor FETCH_HEAD HEAD ||
        fail "origin/main has newer commits: git pull --rebase origin main, then run this again."
    ci_passed "$(git rev-parse HEAD)"
    n=$(($(current) + 1))
    ! git rev-parse -q --verify "refs/tags/v$n" >/dev/null || fail "v$n is already tagged."
    before=$(git rev-parse HEAD)
    tmp=$(mktemp -d)
    # Until it is pushed, whatever goes wrong puts the checkout back. The
    # tree was clean, so only this script's own changes are undone.
    trap 'git reset -q --hard "$before"; rm -rf "$tmp"' EXIT
    trap 'exit 1' INT TERM

    sed -i.bak "s/^version = \"[0-9]*\.0\.0\"/version = \"$n.0.0\"/" Cargo.toml
    sed -i.bak "s/^\(Version: *\).*/\1$n/" "$SPEC"
    rm -f Cargo.toml.bak "$SPEC.bak"
    cargo update -q --workspace
    printf '* %s virt-oxide contributors - %s-1\n- %s\n\n' \
        "$(LC_ALL=C date -u '+%a %b %d %Y')" "$n" "$(echo "$what" | sed 's/%/%%/g')" >"$tmp/new"
    insert '^[*] ' "$tmp/new" "$SPEC" i
    printf '    <release version="%s" date="%s"/>\n' "$n" "$(date -u +%F)" >"$tmp/new"
    insert '<releases>' "$tmp/new" "$META" a
    printf '## v%s\n\n- %s\n\n' "$n" "$what" >"$tmp/new"
    insert '^## v' "$tmp/new" CHANGELOG.md i
    check "$n"

    # The feature commit's trailers (Co-Authored-By and the like) go along.
    trailers=$(git log -1 --format='%(trailers:only)')
    git commit -qam "v$n: $what${trailers:+

$trailers}"
    git push -q origin HEAD:refs/heads/main ||
        fail "The push failed, so v$n was undone here. If someone else pushed first: git pull --rebase origin main, then run this again."
    trap - EXIT
    rm -rf "$tmp"
    echo "Pushed v$n to main. Will tags it with the Tag versions button on GitHub."
}

usage="usage: $0 cut \"What people can do now.\" | untagged | newest | check v<number> | notes v<number>"
case $* in untagged | newest)
    "$1"
    exit
    ;;
esac
[ $# = 2 ] && [ -n "$2" ] || fail "$usage"
case $1 in
cut) cut_version "$2" ;;
check | notes)
    n=${2#v}
    case $n in "$2" | '' | *[!0-9]*) fail "$usage" ;; esac
    if [ "$1" = check ]; then
        check "$n"
    else
        changes "$n"
        echo
        cat packaging/release-downloads.md
    fi
    ;;
*) fail "$usage" ;;
esac
