#!/usr/bin/env bash
#
# Cut a pollen release: bump the version, commit, tag, and offer to push.
# CI publishes from the tag and refuses when Cargo.toml disagrees with it, so
# this script is the only supported way to release.

set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

DEFAULT_BRANCH="main"

usage() {
  cat <<'EOF'
Usage: scripts/release.sh app (<version> | --major | --minor | --patch) [--dry-run]

Bump the version in Cargo.toml and Cargo.lock, commit, tag `v<version>`, and
ask before pushing. Pushing the tag is what publishes the release.

Arguments:
  app          what to release: the CLI, the crates and the Python package,
               which share one version
  <version>    the new version, in semver form (e.g. 1.4.0 or 1.4.0-rc1)

Options:
  --major      release the next major version (1.3.2 -> 2.0.0)
  --minor      release the next minor version (1.3.2 -> 1.4.0)
  --patch      release the next patch version (1.3.2 -> 1.3.3)
  --dry-run    report what would change, then stop
  -h, --help   show this help

A prerelease is only cut, and only followed, with an explicit version.

Examples:
  scripts/release.sh app --patch --dry-run
  scripts/release.sh app --patch
  scripts/release.sh app 1.4.0-rc1
EOF
}

die() {
  echo "error: $*" >&2
  exit 1
}

usage_error() {
  usage >&2
  echo >&2
  die "$@"
}

case "${1:-}" in
  -h | --help)
    usage
    exit 0
    ;;
  app) shift ;;
  chart) usage_error "this repository has no chart; the only artefact is \`app\`" ;;
  "") usage_error "an artefact is required: \`app\`" ;;
  *) usage_error "the first argument must be the artefact, \`app\`, not \`$1\`" ;;
esac

dry_run=false
target=""

while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry_run=true ;;
    -h | --help)
      usage
      exit 0
      ;;
    --major | --minor | --patch | [!-]*)
      [ -z "$target" ] ||
        usage_error "give exactly one version or bump flag, not both ${target} and $1"
      target="$1"
      ;;
    *) usage_error "unknown option \`$1\`" ;;
  esac
  shift
done

[ -n "$target" ] ||
  usage_error "a version, or one of --major, --minor and --patch, is required"
[[ "$target" =~ ^(--.*|[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?)$ ]] ||
  usage_error "\`${target}\` is not a semver version"

command -v cargo >/dev/null || die "cargo is not on PATH"
cargo set-version --help >/dev/null 2>&1 ||
  die "cargo-set-version is missing; run \`mise install\`"

current="$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')"

case "$target" in
  --*)
    [[ "$current" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] ||
      die "cannot apply ${target} to the prerelease ${current}; give an explicit version"
    major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[3]}"
    case "$target" in
      --major) version="$((major + 1)).0.0" ;;
      --minor) version="${major}.$((minor + 1)).0" ;;
      --patch) version="${major}.${minor}.$((patch + 1))" ;;
    esac
    ;;
  *) version="$target" ;;
esac

tag="v${version}"
branch="$(git rev-parse --abbrev-ref HEAD)"

[ "$branch" = "$DEFAULT_BRANCH" ] ||
  die "releases are cut from ${DEFAULT_BRANCH}, not ${branch}"
[ -z "$(git status --porcelain)" ] ||
  die "the working tree is dirty; commit or stash first"
git rev-parse --verify --quiet "refs/tags/${tag}" >/dev/null &&
  die "the tag ${tag} already exists"

git fetch --quiet origin "$branch"
behind="$(git rev-list --count "HEAD..origin/${branch}")"
[ "$behind" -eq 0 ] ||
  die "${branch} is ${behind} commit(s) behind origin; pull first"

# 2 is "no such ref"; any other failure leaves the question open.
remote_tag=0
git ls-remote --exit-code --tags origin "refs/tags/${tag}" >/dev/null || remote_tag=$?
case "$remote_tag" in
  0) die "the tag ${tag} already exists on origin" ;;
  2) ;;
  *) die "cannot list the tags on origin" ;;
esac

if [ "$dry_run" = true ]; then
  cat <<EOF
release: app
version: ${current} -> ${version}
commit:  release ${version}
tag:     ${tag}
nothing was changed (dry run)
EOF
  exit 0
fi

cargo set-version --workspace "$version"
cargo check --quiet --locked >/dev/null

git add Cargo.toml Cargo.lock
git commit --quiet --message "release ${version}"
git tag --annotate "$tag" --message "pollen ${version}"

echo "committed and tagged ${tag} on ${branch}."

if [ ! -t 0 ]; then
  echo "not a terminal, so nothing was pushed. To publish:" >&2
  echo "  git push origin ${branch} ${tag}" >&2
  exit 0
fi

printf 'push %s and %s to origin? this publishes the release. [y/N] ' "$branch" "$tag"
read -r reply
case "$reply" in
  [yY] | [yY][eE][sS])
    git push origin "$branch" "$tag"
    echo "pushed. CI publishes the release from ${tag}."
    ;;
  *)
    echo "nothing was pushed. To publish:"
    echo "  git push origin ${branch} ${tag}"
    ;;
esac
