#!/bin/sh
# Dumps the databases scylla and spicedb each day, in the custom format of pg_dump, and keeps
# the dumps of the last BACKUP_KEEP_DAYS days. The roles of SpiceDB are in the database spicedb:
# a restore needs the two dumps of the same day.
set -eu
while true; do
  day=$(date -u +%Y-%m-%d)
  for db in scylla spicedb; do
    pg_dump -Fc -d "$db" -f "/backups/$db-$day.dump.tmp"
    mv "/backups/$db-$day.dump.tmp" "/backups/$db-$day.dump"
  done
  find /backups -name '*.dump' -mtime +"$BACKUP_KEEP_DAYS" -delete
  sleep 86400
done
