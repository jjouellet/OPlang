#!/bin/bash
# The half of `./oplang deploy` that runs on the server. It can run as often as
# you like: what is there already stays, and visitors notice nothing.
# Usage: server.sh look                 whether this server will do
#        server.sh put example.com ID   puts the program next to this file online
#
# Everything of a site is in /opt/oplang/example.com. There are two places for
# the program, a and b, and `current` is the one that visitors get. A new version
# goes into the other one, and only gets visitors once it works.
set -euo pipefail
umask 022
# ssh brings the language of your computer along, and this reads what others say.
export LC_ALL=C.UTF-8 LANGUAGE=
say() { echo "$*" || true; }
fail() { say "error: $*" >&2; exit 1; }
# Whether something here answers on this port.
taken() { (: <"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }
# Whether version $2 is $1 or newer.
newer() { [ "$(printf '%s\n' "$1" "$2" | sort -V | head -n 1)" = "$1" ]; }
# Whether Caddy only has the settings that it came with, which show a page about Caddy.
caddyfile=/etc/caddy/Caddyfile
untouched() { [ ! -e $caddyfile ] || [[ $(dpkg-query -W -f '${Conffiles}\n' caddy 2>/dev/null) = *"Caddyfile $(md5sum <$caddyfile | cut -d' ' -f1)"* ]]; }

look() {
  local os port libc caddy
  os=$(. /etc/os-release && echo "$PRETTY_NAME") || os="something else"
  libc=$(getconf GNU_LIBC_VERSION 2>/dev/null | cut -d' ' -f2) || true
  # What programs need is what they were built with, see the Dockerfile.
  { [ -d /run/systemd/system ] && command -v apt-get && newer 2.34 "${libc:-0}"; } >/dev/null ||
    fail "this server has $os. It has to be Debian 12 or newer, or Ubuntu 22.04 or newer."
  if command -v caddy >/dev/null; then
    caddy=$(caddy version | sed 's/^v//; s/ .*//')
    newer 2.9 "$caddy" || fail "this server has Caddy $caddy, and this needs 2.9 or newer. Take it off with: apt remove caddy. Then this installs a newer one, which keeps its settings."
    if [ -r $caddyfile ] && ! untouched && ! grep -q '^[[:space:]]*admin unix/' $caddyfile; then
      fail "Caddy has to take its settings from root and nobody else. The way it comes, every program on this server can change them, so one that gets hacked could take over all sites. Put this at the top of $caddyfile, or only the line in the middle if it has such a block already:
{
	admin unix//var/lib/caddy/admin.sock
}
Then restart Caddy with: systemctl restart caddy. And run this again."
    fi
  fi
  ! systemctl -q is-active caddy || return 0
  for port in 80 443; do
    ! taken $port || fail "another web server, such as nginx or Apache, already answers on port $port of this server. Two of them do not go together, so take that one off, or use a server of its own."
  done
}
[ "$1" = put ] || { look; echo "oplang $(id -u) $(uname -m)"; exit; }

domain=$2 id=$3
here=$(cd "$(dirname "$0")" && pwd)
# The settings in there can have keys in them.
clean() { case $here in /tmp/oplang.*) rm -rf "${here:?}" ;; esac; }
trap clean EXIT
# This goes on to its end when the line breaks.
trap '' HUP PIPE
[ "$(id -u)" = 0 ] || fail "only root can do this."
# Where the line broke before this began, such a folder with settings stayed.
# Not the one that this runs from: it has the date of the computer that sent it.
find /tmp -maxdepth 1 -type d -name 'oplang.??????????' ! -path "$here" \( -user root -o -user "${SUDO_USER:-root}" \) -mmin +1440 -exec rm -rf {} + 2>/dev/null || true
look
cd "$here"
# Whoever can open this could keep everyone from updating anything.
(umask 077; : >>/run/oplang-deploy.lock)
exec 9>/run/oplang-deploy.lock
flock -n 9 || { say "Someone else is putting something on this server. Waiting for that..."; flock 9; }
# Nor does Ctrl-C leave a half-installed package behind.
trap '' INT

home=/opt/oplang/$domain unit=oplang-$domain@ log=/var/log/oplang-deploy.log
old=$(readlink "$home/current" || true)
new=a; [ "$old" != a ] || new=b
to=$home/$new
# The name of its user, who also owns its database. Linux allows 32 letters.
name=op_${domain//./_}
[ ${#name} -le 32 ] || name=${name:0:23}_$(printf %s "$domain" | sha256sum | cut -c1-8)
# The way from Caddy to the program: a socket, with .a or .b behind this name.
door=/run/oplang/$name
# Runs the program in place $1, a or b, with its settings, as the user that it has.
run() { local at=$home/$1; shift; systemd-run --quiet --wait --pipe --collect -p User="$name" -p EnvironmentFile="$at/settings" -p EnvironmentFile="$at/own" "$at/app" "$@" </dev/null; }
# Ends an update that does not work, while the old version still has the visitors.
# By then the database can have rules of the new version, which are in the way of
# the old one. Its own `migrate` takes them out again.
changed=
give_up() {
  local said
  [ -n "$old" ] || fail "$1."
  if [ -z "$changed" ] || said=$(run "$old" migrate 2>&1); then fail "$1. The old version goes on."; fi
  say "$said" >&2
  fail "$1. The old version still has the visitors, but the database could not be put back for it, for the reason above. Like this it may not start again. So put a version online that works, or do what it says there."
}
# Does something that says a lot, which only matters if it fails.
quietly() { "$@" >>"$log" 2>&1 </dev/null 9>&- || { tail -n 15 "$log" >&2; fail "this did not work: $*. All of it is in $log on the server."; }; }
# Keeps what comes in, in a file that only root can read.
secret() { (umask 077; cat >"$1.new"); mv "$1.new" "$1"; }
# Puts file $1 at $2, as a whole or not at all. The version that visitors have
# needs it too, so half of it would be bad when the disk is full.
place() { install -m 644 "$1" "${2%/*}/.oplang" && mv "${2%/*}/.oplang" "$2"; }

# ---- the program and its settings, where nobody uses them yet ----
[ ! -e "/etc/systemd/system/$unit.service" ] || systemctl stop "$unit$new".{socket,service}
id -u "$name" >/dev/null 2>&1 || useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$name"
mkdir -p "$to"
# Only its own user has to run it.
install -m 750 -g "$name" app "$to/app"
# What the file does not mention stays as it is.
{ [ -z "$old" ] || cat "$home/$old/settings"; cat settings; } | awk -F= '{ all[$1] = $0 } END { for (n in all) print all[n] }' | sort | secret "$to/settings"
printf %s $new >"$to/place"
printf %s "$id" >"$to/id"
printf '%s\n' OP_PROXIES=1 "OP_URL=https://$domain" | secret "$to/own"
run $new check >/dev/null || exit 3

# ---- Caddy, for HTTPS, and Postgres ----
ours=; [ ! -e stores ] || grep -q '^DATABASE_URL="..*"$' "$to/settings" || ours=yes
need=()
[ -z "$ours" ] || [ -n "$(pg_lsclusters -h 2>/dev/null || true)" ] || need+=(postgresql)
command -v caddy >/dev/null || need+=(caddy)
command -v curl >/dev/null || need+=(curl)
if [ ${#need[@]} -gt 0 ]; then
  say "Installing ${need[*]} on the server. This is only needed once..."
  export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l
  apt() { quietly apt-get -q -y -o DPkg::Lock::Timeout=600 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold "$@"; }
  # A new server is often busy with its first updates. This one does not wait.
  update() {
    for _ in $(seq 200); do
      ! apt-get -q update >>"$log" 2>&1 </dev/null || return 0
      tail -n 5 "$log" | grep -q /lists/lock || break
      sleep 3
    done
    apt update
  }
  update
  [ -e /etc/ssl/certs/ca-certificates.crt ] || apt install ca-certificates
  if [[ " ${need[*]} " = *" caddy "* ]]; then
    if ! grep -rqs dl.cloudsmith.io/public/caddy/stable /etc/apt/sources.list.d; then
      install -m 644 caddy.sources /etc/apt/sources.list.d/caddy.sources
      printf '%s\n' '// Where the system updates itself, Caddy is a part of that.' \
        'Unattended-Upgrade::Origins-Pattern { "origin=cloudsmith/caddy/stable"; };' >/etc/apt/apt.conf.d/52oplang-caddy
      update
    fi
    # The one that comes with the system is too old, if there is one.
    [[ $(apt-cache policy caddy) = *dl.cloudsmith.io* ]] || fail "the place where Caddy comes from, dl.cloudsmith.io, does not work at the moment. The reason is in $log on the server. Try again later."
  fi
  apt install "${need[@]}"
  if [[ " ${need[*]} " = *" postgresql "* ]]; then
    # Where the language of the server is set wrong, it comes without any place
    # for databases, and calls that a success.
    [ -n "$(pg_lsclusters -h)" ] || quietly pg_createcluster --locale C.UTF-8 "$(ls /usr/lib/postgresql | sort -V | tail -n 1)" main
    # It comes with 100 connections, however large the server is. That is little
    # for several sites, or for one that uses many processors.
    for each in /etc/postgresql/*/main/conf.d; do
      awk '/^MemTotal/ { n = int($2 / 20480); print "# Made by `oplang deploy`.\nmax_connections = " (n < 100 ? 100 : n > 1000 ? 1000 : n) }' /proc/meminfo >"$each/oplang.conf"
    done
    quietly systemctl restart postgresql
  fi
fi
sites=/etc/caddy/oplang
if ! grep -qsx "import $sites/\*" $caddyfile; then
  # What someone wrote stays.
  if untouched; then
    systemctl stop caddy
    printf '{\n\tadmin unix//var/lib/caddy/admin.sock\n}\n' >caddyfile
    place caddyfile $caddyfile
  fi
  printf '\n# The sites that `oplang deploy` put here.\nimport %s/*\n' "$sites" >>$caddyfile
fi
# Normally, one crash of Caddy takes all sites off until someone notices.
if [ "$(systemctl show -p Restart --value caddy)" = no ]; then
  mkdir -p /etc/systemd/system/caddy.service.d
  printf '# Made by `oplang deploy`.\n[Unit]\nStartLimitIntervalSec=0\n[Service]\nRestart=always\nRestartSec=1\n' >/etc/systemd/system/caddy.service.d/oplang.conf
  systemctl daemon-reload
fi
if command -v ufw >/dev/null && [[ $(ufw status) = *"Status: active"* ]]; then
  for each in 80/tcp 443/tcp 443/udp; do quietly ufw allow $each; done
fi

if [ -n "$ours" ]; then
  # Postgres knows its user by the user of the program, so there is no password.
  sql() { (cd / && runuser -u postgres -- psql -qtAX -v ON_ERROR_STOP=1 -c "$1"); }
  [ -n "$(sql "select 1 from pg_roles where rolname = '$name'")" ] || sql "create role \"$name\" login"
  [ -n "$(sql "select 1 from pg_database where datname = '$name'")" ] ||
    sql "create database \"$name\" owner \"$name\" template template0 encoding 'UTF8' locale 'C.UTF-8'"
  sql "revoke all on database \"$name\" from public"
  # The others still need some, whatever this one does.
  sql "alter role \"$name\" connection limit $(($(sql 'show max_connections') * 3 / 4))"
  echo "DATABASE_URL=postgres://$name@%2Fvar%2Frun%2Fpostgresql:$(sql 'show port')/$name" >>"$to/own"
fi
if [ -e stores ]; then
  say "Updating the database..."
  # The old version needs its rules in there for as long as it has the visitors,
  # or it would not start again. So this only adds, and the rest follows below.
  changed=yes
  run $new migrate ${old:+add} >/dev/null || give_up "the database could not be updated"
fi

# ---- the new version, next to the old one ----
cat >socket <<END
# Made by \`oplang deploy\`, which writes it again each time.
[Unit]
Description=$domain, the way in (%i)

[Socket]
# Only Caddy can use it. It stays while the program starts again, so visitors only
# wait. In that moment, another program could take over a port, and get them all.
ListenStream=$door.%i
SocketUser=$(systemctl show -p User --value caddy)
SocketMode=0600
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
END
cat >service <<END
# Made by \`oplang deploy\`, which writes it again each time.
[Unit]
Description=$domain, made with OPlang (%i)
After=network-online.target postgresql.service
Wants=network-online.target
Requires=$unit%i.socket
# However often it stops, it starts again.
StartLimitIntervalSec=0

[Service]
User=$name
EnvironmentFile=$home/%i/settings
EnvironmentFile=$home/%i/own
ExecStart=$home/%i/app serve
StandardInput=socket
StandardOutput=journal
# It says when it is ready.
Type=notify
TimeoutStartSec=40
Restart=always
RestartSec=1
# When someone has just paid, it needs up to 78 seconds to stop.
TimeoutStopSec=85
# The rest is for Postgres and Caddy. The program divides what it gets.
MemoryMax=60%
# It can use the network and its own database, and nothing else here.
CapabilityBoundingSet=
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectProc=invisible
ProtectClock=yes
ProtectHostname=yes
ProtectControlGroups=yes
ProtectKernelLogs=yes
ProtectKernelModules=yes
ProtectKernelTunables=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
RemoveIPC=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
UMask=0077

[Install]
WantedBy=multi-user.target
END
for kind in socket service; do place $kind "/etc/systemd/system/$unit.$kind"; done
systemctl daemon-reload
say "Starting it..."
began=$(date +%s) why=
# What someone said since then.
heard() { journalctl --sync 2>/dev/null || true; journalctl -q -u "$1" --since "@$began" -o cat || true; }
if systemctl start "$unit$new.service" 2>/dev/null; then
  code=$(curl -s -o /dev/null -m 40 -w '%{http_code}' --unix-socket "$door.$new" -H "Host: $domain" -H 'X-Forwarded-For: 127.0.0.1' http://localhost/) || true
  case $code in [1-4]??) ;; 5??) why="its front page fails with $code" ;; *) why="its front page does not answer" ;; esac
else
  why="it does not start"
fi
if [ -n "$why" ]; then
  systemctl stop "$unit$new".{socket,service}
  heard "$unit$new.*" | tail -n 15 >&2
  give_up "$why"
fi

# ---- visitors ----
# Caddy looks up a or b for every request, so that it never has to load its
# settings again for an update. That would end connections that are just made.
cat >site <<END
# Made by \`oplang deploy\`, which writes it again each time.
$domain {
	# So that \`oplang deploy\` can see whether the domain leads here.
	@deploy header Oplang-Deploy {file.$home/current/id}
	respond @deploy "here {header.Oplang-Deploy}"
	encode zstd gzip
	vars place {file.$home/current/place}
	reverse_proxy unix/$door.{vars.place} {
		# If more come at once than the socket has room for.
		lb_try_duration 10s
		transport http {
			# The program ends a connection that nobody uses after 15 seconds.
			# Caddy has to be first, or it sends a request just when that happens.
			keepalive 10s
			# If the program is gone, visitors wait until it is back, but not
			# forever. After a payment, an answer can take 78 seconds.
			response_header_timeout 100s
		}
	}
}
END
mkdir -p "$sites"
# Many people type www. too. That works if it leads to the same place.
twin=www.$domain; [ "$domain" = "${domain#www.}" ] || twin=${domain#www.}
where() { getent ahosts "$1" | cut -d' ' -f1 | sort -u; }
leads=$(where "$domain" || true)
if [ -e "$sites/$twin" ]; then
  # That is a site too. Up to now, it had this name for that.
  cp "$sites/$twin" twin
  sed "/^$domain {\$/,/^}\$/d" twin >alone
  place alone "$sites/$twin"
elif [ -n "$leads" ] && [ "$leads" = "$(where "$twin" || true)" ]; then
  printf '%s {\n\tredir https://%s{uri} permanent\n}\n' "$twin" "$domain" >>site
fi
site=$sites/$domain
# Whether Caddy has a certificate for it. Without one, it does not even answer.
certified() { curl -sk -o /dev/null -m 9 --resolve "$domain:443:127.0.0.1" -H "Oplang-Deploy: $id" "https://$domain/"; }
# When it has none, loading its settings again makes it ask for one right away.
if ! cmp -s site "$site" || ! systemctl -q is-active caddy || ! certified; then
  [ ! -e "$site" ] || cp "$site" before
  place site "$site"
  if ! systemctl reload-or-restart caddy; then
    if [ -e before ]; then place before "$site"; else mv "$site" refused; fi
    [ ! -e twin ] || place twin "$sites/$twin"
    systemctl stop "$unit$new".{socket,service}
    heard caddy | grep '"level":"error"' >&2 || true
    give_up "Caddy does not take the new site"
  fi
fi
# From here on, visitors get the new version, all at once. If the power fails
# halfway, both versions start again, so all of the new one has to be on the disk.
sync -f "$home" /etc
systemctl -q enable caddy "$unit$new".{socket,service}
ln -sfn "$new" "$home/next" && mv -T "$home/next" "$home/current"
sync -f "$home"
# What only the old version needed in the database is in the way of the new one
# now. Someone who is just saving can keep a table busy, so this tries twice.
left=
if [ -n "$old" ]; then
  # First, so that the old version does not come back after a restart of the
  # server. Without its rules it would try to start forever.
  systemctl -q disable "$unit$old".{socket,service}
  [ -z "$changed" ] || run $new migrate >/dev/null 2>&1 || run $new migrate >/dev/null || left=yes
  # Until the last request on the way to it has arrived. It finishes them all.
  sleep 1
  systemctl stop --no-block "$unit$old".{socket,service}
fi
[ -z "$left" ] || fail "the new version is online, but the database still has rules that only the old one needed, for the reason above. They can refuse what the new one allows. Run this again."

certified && exit
trap - INT
say "Getting a certificate for HTTPS..."
why= end=$((SECONDS + 60))
until certified; do
  [ -z "$why" ] && [ $SECONDS -lt $end ] || { say "Caddy did not get one yet: ${why:-it is still trying.}"; exit 4; }
  sleep 0.5
  why=$(heard caddy | sed -n "/could not get certificate.*\"identifier\":\"$domain\"/s/.*\"error\":\"\(.*\)\"}$/\1/p" | tail -n 1 | tr -d '\\')
done
