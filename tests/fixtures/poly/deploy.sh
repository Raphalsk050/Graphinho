#!/usr/bin/env bash
# Deploys the app.
source ./lib.sh
. "$(dirname "$0")/common.sh"

readonly TARGET="prod"
RETRIES=3

# Builds everything.
build() {
  log "building"
  compile "$TARGET" | tee out.log
}

function deploy {
  build
  retry "$RETRIES" upload
}

deploy "$@"
