#!/usr/bin/env bash
# Build for oracle-vm (aarch64, glibc 2.35) and deploy through Aquifer.
# Aquifer health-checks the new release and rolls back on failure.
# The geo database (DB-IP City Lite, CC BY 4.0) is not part of the release: Aquifer only
# accepts single-file releases here. It lives on the VM at ~/xtrackr-geo/dbip.mmdb (group apps)
# and XTRACKR_GEO_DB points to it. Replace it by atomic rename; the server maps it read-only.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
[[ -z $(git status --porcelain) ]] || { echo 'Deploy requires a clean tree' >&2; exit 1; }
sha=$(git rev-parse HEAD)
export XTRACKR_BUILD_SHA=$sha
cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.35 -p xtrackr --bin xtrackr
bin=target/aarch64-unknown-linux-gnu/release/xtrackr
ls -l "$bin"
remote=/tmp/xtrackr-$sha
scp -q "$bin" "oracle-vm:$remote"
status=0
ssh oracle-vm aq deploy xtrackr "$remote" || status=$?
ssh oracle-vm unlink "$remote"
((status == 0)) || exit "$status"
ssh oracle-vm curl -fsS --max-time 5 http://127.0.0.1:8790/healthz |
  python3 -c 'import json,sys; assert json.load(sys.stdin)["sha"]==sys.argv[1], "SHA mismatch"' "$sha" ||
  { ssh oracle-vm aq rollback xtrackr; exit 1; }
echo "Deployed $sha"
