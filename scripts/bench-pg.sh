#!/usr/bin/env bash
# RQ3 bench database on the bench host: a private PostgreSQL 18 cluster under the
# current user (port 55450, loopback only), separate from any production cluster.
# Durability settings are left at PostgreSQL defaults (fsync and synchronous_commit on).
# Usage: bench-pg.sh start|stop|status. "start" creates the cluster and database once.
set -euo pipefail
cmd=${1:-status}
B=$HOME/xtrackr-bench; BIN=/usr/lib/postgresql/18/bin
mkdir -p $B
if [ ! -d $B/pg ]; then $BIN/initdb -D $B/pg -U xtrackr --auth=trust -E UTF8 >/dev/null; fi
cat > $B/pg/postgresql.auto.conf <<CONF
listen_addresses = '127.0.0.1'
port = 55450
unix_socket_directories = '$B'
shared_buffers = '256MB'
max_connections = 50
CONF
case $cmd in
  start)
    $BIN/pg_ctl -D $B/pg -l $B/pg.log -w start >/dev/null
    $BIN/createdb -h 127.0.0.1 -p 55450 -U xtrackr xtrackr_bench 2>/dev/null || true
    $BIN/psql -h 127.0.0.1 -p 55450 -U xtrackr -d xtrackr_bench -Atc "select version()" ;;
  stop) $BIN/pg_ctl -D $B/pg -w stop ;;
  status) $BIN/pg_ctl -D $B/pg status || true ;;
esac
