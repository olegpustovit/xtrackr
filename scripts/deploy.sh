#!/usr/bin/env bash
# Build for oracle-vm (aarch64, glibc 2.35) and deploy through Aquifer.
# Aquifer health-checks the new release and rolls back on failure.
# The release is a directory: the binary plus the optional geo database (DB-IP City Lite,
# CC BY 4.0), kept on the VM at ~/xtrackr-geo/dbip.mmdb so it is not uploaded every time.
# Set XTRACKR_GEO_DB=/srv/apps/xtrackr/current/dbip.mmdb to use it.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
[[ -z $(git status --porcelain) ]] || { echo 'Deploy requires a clean tree' >&2; exit 1; }
sha=$(git rev-parse HEAD)
export XTRACKR_BUILD_SHA=$sha
cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.35 -p xtrackr --bin xtrackr
bin=target/aarch64-unknown-linux-gnu/release/xtrackr
ls -l "$bin"
remote=/tmp/xtrackr-$sha
ssh oracle-vm mkdir -p "$remote"
scp -q "$bin" "oracle-vm:$remote/xtrackr-$sha"
ssh oracle-vm bash -c "'test -f ~/xtrackr-geo/dbip.mmdb && cp ~/xtrackr-geo/dbip.mmdb $remote/ || true'"
status=0
ssh oracle-vm aq deploy xtrackr "$remote" || status=$?
ssh oracle-vm rm -r "$remote"
((status == 0)) || exit "$status"
ssh oracle-vm curl -fsS --max-time 5 http://127.0.0.1:8790/healthz |
  python3 -c 'import json,sys; assert json.load(sys.stdin)["sha"]==sys.argv[1], "SHA mismatch"' "$sha" ||
  { ssh oracle-vm aq rollback xtrackr; exit 1; }
echo "Deployed $sha"
