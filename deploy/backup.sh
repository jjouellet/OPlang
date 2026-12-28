#!/bin/bash
# Makes the backups of one site, and reads them. It is on the server, where
# systemd runs it every day: as the user who has the database of that site, with
# what OP_BACKUP and its companions say. restic encrypts them before they leave.
# Usage: backup.sh make example.com        one more, and removes old ones
#        backup.sh list example.com        which ones there are
#        backup.sh get example.com ID      what is in one
#        backup.sh print example.com DB    what one of this database would have in it now
set -euo pipefail
export LC_ALL=C.UTF-8 TZ=UTC
does=$1 domain=$2 more=${3:-} home=/opt/oplang/$2

# All that a site keeps, as one file that people can read and psql understands:
# its settings as comments, and then its database. Its end says that all is there.
print() {
  echo "-- What $domain kept on $(date '+%Y-%m-%d at %H:%M') UTC. To put it back: ./oplang restore"
  echo "-- Its settings, as in the file .env.$domain:"
  # The first is not there when no program is, and only a database.
  for each in current/settings backup; do [ ! -e "$home/$each" ] || cat "$home/$each"; done | sed 's/^/--   /'
  if [ "$more" = nothing ]; then echo "-- It has no database on this server."; else (cd / && pg_dump --no-owner --no-acl ${more:+"$more"}); fi
}
if [ "$does" = print ]; then print; exit; fi

[ -n "${OP_BACKUP:-}" ] || { echo "OP_BACKUP is not set, so there are no backups of $domain." >&2; exit 1; }
export RESTIC_REPOSITORY=${OP_BACKUP%/}/$domain RESTIC_PASSWORD=$OP_BACKUP_KEY RESTIC_CACHE_DIR=$CACHE_DIRECTORY
# A name and a password for wherever that is.
export AWS_ACCESS_KEY_ID=${OP_BACKUP_USER:-} AWS_SECRET_ACCESS_KEY=${OP_BACKUP_PASSWORD:-}
export RESTIC_REST_USERNAME=${OP_BACKUP_USER:-} RESTIC_REST_PASSWORD=${OP_BACKUP_PASSWORD:-}
# For another server, restic starts `ssh`, and finds this one first.
if [ -e "$home/backup.key" ]; then
  mkdir -p "$CACHE_DIRECTORY/bin"
  cat >"$CACHE_DIRECTORY/bin/ssh" <<END
#!/bin/sh
exec $(command -v ssh) -F none -i "$home/backup.key" -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=30 \
  -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$CACHE_DIRECTORY/known_hosts" "\$@" 2>"$CACHE_DIRECTORY/said"
END
  chmod 700 "$CACHE_DIRECTORY/bin/ssh"
  PATH=$CACHE_DIRECTORY/bin:$PATH
  # restic can end before it has passed on why nobody gets in there.
  : >"$CACHE_DIRECTORY/said"
  trap '[ $? = 0 ] || cat "$CACHE_DIRECTORY/said" >&2' EXIT
fi
# Backups of this server do not count for how many are kept of another one, where
# the site was before. An empty new site would push those out otherwise.
[ -s "$CACHE_DIRECTORY/server" ] || echo "server-$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')" >"$CACHE_DIRECTORY/server"
server=$(<"$CACHE_DIRECTORY/server")

case $does in
  make)
    # restic goes on trying for 15 minutes, also when it is the password that is wrong.
    # The first time with these settings, someone waits for this.
    soon=()
    [ "$CACHE_DIRECTORY/last" -nt "$home/backup" ] || soon=(timeout 20)
    if ! why=$("${soon[@]}" restic cat config 2>&1 >/dev/null); then
      [[ $why != *"wrong password"* ]] || { echo "$why" >&2; exit 1; }
      # There is none yet, or nobody gets in. For most reasons, this then says so.
      "${soon[@]}" restic init >/dev/null || {
        [ $? != 124 ] || grep ' retrying ' <<<"$why" | tail -n 1 >&2 || echo "The place that OP_BACKUP names does not answer." >&2
        exit 1
      }
    fi
    # Only takes away what one that was cut off has left.
    restic unlock >/dev/null
    if ! said=$(print | restic backup --stdin --stdin-filename "$domain.sql" --host "$server"); then
      # What there is of it would look like a whole one.
      id=$(sed -n 's/^snapshot \([0-9a-f]*\) saved$/\1/p' <<<"$said")
      [ -z "$id" ] || restic forget "$id" >/dev/null
      exit 1
    fi
    touch "$CACHE_DIRECTORY/last"
    # Of one day, that would only be the last. But someone may make one by hand, just
    # after something went wrong.
    keep=(--keep-last 7 --keep-daily 7 --keep-weekly 5 --keep-monthly 12)
    restic forget --host "$server" "${keep[@]}" >/dev/null
    # Then all that is older than 13 months, also from other servers. But never only by
    # the time: if the clock of the server is wrong once, that would be everything.
    restic forget --group-by '' "${keep[@]}" --keep-within 1y1m --prune >/dev/null
    echo "The backup of $domain is made."
    ;;
  list)
    all=$(restic snapshots)
    awk -v server="$server" '$1 ~ /^[0-9a-f]+$/ && $2 ~ /^20/ { print $1 "  " $2 " " substr($3, 1, 5) ($4 == server ? "" : "  from another server, or from before the site was taken off here") }' <<<"$all"
    ;;
  get) restic dump "$more" "$domain.sql" ;;
esac
