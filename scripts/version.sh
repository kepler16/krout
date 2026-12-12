#!/usr/bin/env bash
# Prints the release version of a commit as yyyy.mm.dd.commit-count: the date
# the commit was made, in UTC, and the number of commits it contains.
set -euo pipefail

revision="${1:-HEAD}"
date="$(TZ=UTC git show --no-patch --format=%cd --date=format-local:%Y.%m.%d "$revision")"
count="$(git rev-list --count "$revision")"
echo "$date.$count"
