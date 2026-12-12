default:
    @just --list

build:
    cargo build --release

run:
    cargo run

install: build
    cp target/release/krout ~/.local/bin/krout

test:
    cargo test

lint:
    cargo fmt --check
    cargo clippy --all-targets -- --deny warnings

fmt:
    cargo fmt

# Print the version a release of the given revision would get.
version revision="HEAD":
    @scripts/version.sh {{ revision }}

# Release a commit that is on master: build, publish the image, tag, create the GitHub release.
release revision="master":
    #!/usr/bin/env bash
    set -euo pipefail
    if jj root >/dev/null 2>&1; then
        jj git fetch --quiet
        sha="$(jj log --no-graph --revisions '{{ revision }}' --template commit_id)"
    else
        git fetch --quiet origin master
        sha="$(git rev-parse '{{ revision }}^{commit}')"
    fi
    if ! git merge-base --is-ancestor "$sha" refs/remotes/origin/master; then
        echo "error: $sha is not on origin/master; push it first" >&2
        exit 1
    fi
    version="$(scripts/version.sh "$sha")"
    echo "Releasing $version ($sha)"
    gh workflow run release.yaml --ref master --field sha="$sha"
    echo "Started. Follow it with: gh run watch"
