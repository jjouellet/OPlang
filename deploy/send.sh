# The half of `./oplang deploy` that runs on your computer, and of backup, restore,
# move and remove. The script ./oplang reads this file, and has `run`, `image`,
# `folder`, `new_folder` and `kept_out_of_git` for it. The other half is server.sh. It needs ssh,
# so it is not in Docker: your keys stay out of there.
set -o pipefail
stop() { echo "error: $*" >&2; exit 1; }
does=$1; shift
to=("${1:-}")
case $does in
  deploy) usage="you@server yourdomain.com [folder]" ;;
  backup) usage="you@server yourdomain.com [file]" ;;
  restore) usage="you@server yourdomain.com [file, or one from the list that this shows without it]" ;;
  remove) usage="you@server yourdomain.com"; [ $# = 2 ] || set -- ;;
  move) usage="you@server you@another yourdomain.com [folder]"; to+=("${2:-}"); [ $# = 0 ] || shift ;;
esac
usage="Usage: ./oplang $does $usage"
[ $# = 2 ] || [ $# = 3 ] || stop "$usage"
domain=$(printf %s "$2" | tr A-Z a-z) more=${3:-}
# Whether $1 looks like $2. In the language of many computers, a-z has letters like é in it.
fits() { local LC_ALL=C; [[ $1 =~ $2 ]]; }
# These become a part of commands on the server.
for each in "${to[@]}"; do fits "$each" '^[A-Za-z0-9_]' || stop "$usage"; done
fits "$domain" '^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]([a-z0-9-]{0,61}[a-z0-9])$' && [ ${#domain} -le 200 ] && [[ $more != -* ]] || stop "$usage"
case $does in
  deploy | move)
    # systemd makes names of files out of it, which can have 255 letters.
    [ ${#domain} -le 177 ] || stop "$domain has ${#domain} letters, and a server only takes up to 177."
    folder $does "${more:-.}"; [ -d "$at" ] || stop "there is no folder $at."
    ;;
  backup) more=${more:-$domain-$(date +%Y%m%d-%H%M%S).sql.gz}; [ ! -e "$more" ] || stop "there is a file $more already." ;;
  restore) [ -z "$more" ] || [ -f "$more" ] || fits "$more" '^[0-9a-f]{8}$' || stop "there is no file $more. Without it, this shows the backups that the server has made." ;;
esac
for name in ssh tar curl; do command -v $name >/dev/null || stop "this needs $name on your computer."; done
case $does in deploy | move) kept_out_of_git "$at/.env.$domain" ;; esac

tmp=$(new_folder)
# On a Mac, tar also packs what only a Mac knows about a file.
plain=(); [ "$(uname)" != Darwin ] || plain=(--no-xattrs --no-mac-metadata)
# Of each server: its processor, how to be root there, the password for that, where
# our half is there, and all that was sent. That can have the settings in it. The
# server's half takes those away, unless it never began. The last two only ever
# hold names that the server made for it.
kind=() root=() word=() half=() sent=()
# How many letters go on one line of this terminal.
wide=$( (stty size </dev/tty) 2>/dev/null) || true; wide=${wide#* }
# Shows what server $1 says. Someone may have broken into it, and people and their AI read
# this. So its name is in front of every line, also of one that the terminal would begin
# by itself. And nothing in there moves the cursor, cannot be seen, or changes the order
# of what can.
heard() {
  local LC_ALL=C name="${to[$1]}: " line part end lines=0 room=2000
  [ "${wide:-0}" = 0 ] || room=$((wide - ${#name} - 1))
  [ $room -ge 20 ] || room=20
  while IFS= read -r -n 2000 line || [ -n "$line" ]; do
    [ $((lines += 1)) -le 2000 ] || continue
    line=${line//$'\t'/ }
    line=${line//[[:cntrl:]]/?}
    # The same in UTF-8, and what goes from right to left or has no width.
    line=${line//$'\xc2'[$'\x80'-$'\x9f']/?}
    line=${line//$'\xd8\x9c'/?}
    line=${line//$'\xe2\x80'[$'\x8b'-$'\x8f'$'\xa8'-$'\xae']/?}
    line=${line//$'\xe2\x81'[$'\xa0'-$'\xaf']/?}
    line=${line//$'\xef\xbb\xbf'/?}
    line=${line//$'\xf3\xa0'[$'\x80'-$'\xbf'][$'\x80'-$'\xbf']/?}
    # The key for a server with backups is to copy, and has no place for anything else.
    ! fits "$line" '^restrict,command="internal-sftp" ssh-ed25519 [A-Za-z0-9+/=]{68} [a-z0-9.-]{1,200}$' || { printf '%s%s\n' "$name" "$line"; continue; }
    while [ ${#line} -gt $room ]; do
      part=${line:0:$room} end=
      # At a space, and never inside of a letter that takes several bytes.
      case $part in *' '*) end=${part##* } ;; esac
      [ ${#end} -gt $((room / 2)) ] || part=${part%"$end"}
      while [[ ${line:${#part}:1} = [$'\x80'-$'\xbf'] ]]; do part=${part%?}; done
      printf '%s%s\n' "$name" "$part"
      line=${line:${#part}}
    done
    printf '%s%s\n' "$name" "$line"
  done
  [ $lines -le 2000 ] || printf '%s%s\n' "$name" "(and $((lines - 2000)) lines more)"
}
# Does something on server $1. One connection for everything, so that nobody types
# a password more often than needed. It gets nothing else from this computer.
to_server() { local n=$1; shift; ssh -a -x -o ControlMaster=no -o ControlPath="$tmp/ssh$n" "${to[n]}" "$@"; }
# With `on`, this script gets the answer. With `show`, it is for who reads along.
on() { { to_server "$@" 2>&1 >&3 | heard $1 >&2; } 3>&1; }
show() { to_server "$@" 2>&1 | heard $1; }
# Has our half there do something, as root. If sudo wants a password, that goes first.
as_root() {
  local by=$1 n=$2; shift 2
  if [ -z "${word[n]}" ]; then $by $n ${root[n]} bash "${half[n]}/server.sh" "$@" </dev/null
  else $by $n sudo -k -S -p "''" bash "${half[n]}/server.sh" "$@" <<<"${word[n]}"; fi
}
# What is left to do if this ends too early.
otherwise=
finish() {
  local n busy
  $otherwise || true
  no_db
  for n in "${!to[@]}"; do
    # After Ctrl-C, the server's half goes on to its end, and still needs its folder.
    busy=; [ -z "${sent[n]:-}" ] || busy=$(on $n "sh -c 'for d in${sent[n]}; do if [ -e \$d/busy ]; then touch \$d/gone; echo yes; else rm -rf \$d; fi; done'" 2>/dev/null </dev/null) || true
    [ -z "$busy" ] || echo "${to[n]} goes on with what it has begun." >&2
    ssh -o ControlPath="$tmp/ssh$n" -O exit "${to[n]}" 2>/dev/null || true
  done
  rm -rf "${tmp:?}"
}
trap finish EXIT
# Who we are on server $1, and whether that one will do.
look() {
  local said user cpu typed code=0
  echo "Looking at ${to[$1]}..."
  # The connection goes on in the background, and what it writes to stays open for so long.
  ssh -a -x -M -N -f -o ControlPath="$tmp/ssh$1" -o ControlPersist=60m "${to[$1]}" </dev/null >/dev/null 2>"$tmp/said" || code=$?
  heard $1 <"$tmp/said" >&2
  [ $code = 0 ] || exit 1
  said=$(on $1 bash -s look $does <"$here/deploy/server.sh") || {
    [ $? != 127 ] || stop "this server has no bash. SERVER.md says which systems will do."
    exit 1
  }
  read -r _ user cpu <<<"$(grep '^oplang ' <<<"$said" || true)"
  fits "$cpu" '^[A-Za-z0-9_-]{1,40}$' || stop "the server did not say what it is."
  kind[$1]=$cpu root[$1]= word[$1]= sent[$1]=
  [ "$user" != 0 ] || return 0
  root[$1]=sudo
  ! on $1 sudo -n true 2>/dev/null </dev/null || return 0
  [ -t 0 ] || stop "sudo wants your password on the server. Run this in a terminal of your own, or as root@..."
  for _ in 1 2 3; do
    read -r -s -p "The password of ${to[$1]}, for sudo: " typed || true; echo
    ! on $1 sudo -k -S -p "''" true <<<"$typed" || { word[$1]=$typed; return 0; }
  done
  exit 1
}
# Sends our half to server $1, with what is in folder $2.
send() {
  local at
  mkdir -p "$2"
  cp "$here"/deploy/{server.sh,backup.sh,caddy.sources,caddy.repo,cloudflare} "$2"
  # -m, because the clock of this computer can be another one than that of the server.
  # And others on the server cannot read it, whatever they can do with the files here.
  at=$(tar ${plain[@]+"${plain[@]}"} -C "$2" -czf - . | on $1 "sh -c 'umask 077; d=\$(mktemp -d /var/tmp/oplang.XXXXXXXXXX) && { tar -xmzf - --no-same-owner --no-same-permissions -C \$d || { rm -rf \$d; exit 1; }; } && echo \$d'" | tail -n 1) || true
  fits "$at" '^/var/tmp/oplang\.[A-Za-z0-9]+$' || stop "sending it did not work."
  half[$1]=$at sent[$1]+=" $at"
}
# Saves all that the site keeps, in file $1. Only you can read that. With `before`, it is
# what the site had before its last `restore`. Then 5 means that this is not there.
save() {
  local code=0 keeps=keeps; [ "${2:-}" != before ] || keeps="had before"
  (umask 077; as_root on 0 save "$domain" ${2:-} >"$1") || code=$?
  # When there is no room for it here, ssh still says that all went well.
  if [ $code = 0 ] && ! whole "$1" && ! ends "$1" 'It has no database on this server.'; then
    code=1; echo "error: not all of it got here. Is the disk of this computer full?" >&2
  fi
  [ $code = 0 ] || { rm -f "$1"; return $code; }
  echo "All that $domain $keeps on ${to[0]} is in the file $1. It can have keys in it, and everything about the people who use the site, so keep it safe."
  whole "$1" || echo "Those are only its settings. It has no database on that server."
  kept_out_of_git "$1"
}
# A name for that, which no other one has.
copy_name() {
  local file=
  while file=$domain-$(date +%Y%m%d-%H%M%S)-$1.sql.gz; [ -e "$file" ]; do sleep 1; done
  echo "$file"
}
# Whether all of file $1 is there, with this at its end.
ends() { local said; said=$(gzip -dc "$1" 2>/dev/null | tail -c 2000) && [[ $said = *"$2"* ]]; }
# Whether that is a whole database.
whole() { ends "$1" 'PostgreSQL database dump complete'; }
# Gets what the site had before its last `restore`, unless you have that already. The
# server keeps it until all of it is here.
bring() {
  local code=0
  save "$(copy_name before)" before || code=$?
  [ $code != 5 ] || return 0
  [ $code = 0 ] || stop "what $domain had before did not get here, so nothing was taken off the server. To try again: ./oplang restore ${to[0]} $domain"
  as_root show 0 forget "$domain" || exit 1
}
# What comes next cannot be taken back.
sure() {
  local answer
  echo "$1"
  read -r -p "Type $domain to go on: " answer || true
  [ "$answer" = "$domain" ] || stop "nothing has changed."
}
# Checks, tests and builds the program for server $1, in $tmp/out.
make() {
  local mine with=oplang other=()
  mine=$(docker image inspect -f '{{.Architecture}}' oplang)
  case $mine/${kind[$1]} in
    amd64/x86_64 | arm64/aarch64) ;;
    # The same toolchain, with what it takes to build for the other kind.
    amd64/aarch64 | arm64/x86_64) with=oplang-both other=(--for "${kind[$1]}"); image both $with ;;
    *) stop "programs run on servers with an x86-64 or a 64-bit ARM processor, and this one has another kind (${kind[$1]})." ;;
  esac
  echo "Checking, testing and building the program..."
  (umask 077; mkdir "$tmp/out")
  local mounts=(-v "$tmp/out":/out) args=(deploy "$at" --site "$domain" ${other[@]+"${other[@]}"} -o /out)
  if opens_pages; then with_db "${args[@]}" || exit 1; else "${run[@]}" "${mounts[@]}" $with "${args[@]}" || exit 1; fi
}
missing() { echo "Put it in the file $at/.env.$domain, with one line for each, like APP_NAME=value. Then run this again." >&2; exit 1; }
# The address of server $1, as this computer knows it.
address() { ssh -G "${to[$1]}" 2>/dev/null | sed -n 's/^hostname //p' || true; }
id=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
# Asks the site whether the domain leads to what is there now, $1 times at most.
# Caddy answers that. If it does not, $why says what came instead.
online() {
  local n first
  for n in $(seq $1); do
    [ $n = 1 ] || sleep 2
    ! try || { echo "https://$domain is online."; return 0; }
    case $why in
      # A computer remembers for a while that there was no such name.
      *'(6)'*)
        first=$why
        ! try --connect-to "::$there:" || { echo "https://$domain is online. This computer does not know the address yet, which can take an hour."; return 0; }
        why=$first
        ;;
    esac
  done
  return 1
}
# Whoever answers there can be anyone, so what they say is only compared.
try() {
  local said
  said=$(curl -sS -m 10 -H "Oplang-Deploy: $id" "$@" "https://$domain/" 2>"$tmp/why" | head -c 100 | tr -d '\0') || true
  why="another site answers there"
  [ -n "$said" ] || ! grep -q '^curl: ' "$tmp/why" || why=$(grep '^curl: ' "$tmp/why" | tail -n 1 | LC_ALL=C tr -c '[:print:]\n' '?' | cut -c1-300)
  [ "$said" = "here $id" ]
}

for n in "${!to[@]}"; do look $n; done
case $does in
  deploy)
    make 0
    echo "Sending it..."
    send 0 "$tmp/out"
    tries=5
    as_root show 0 put "$domain" "$id" || case $? in
      3) missing ;;
      # It runs, but nobody can get there yet.
      4) tries=1 ;;
      *) exit 1 ;;
    esac
    echo "Trying https://$domain..."
    address=$(address 0)
    # An address of the newer kind has colons in it, and curl wants it in brackets.
    there=$address record=A other=AAAA
    case $address in *:*) there="[$address]" record=AAAA other=A ;; esac
    ! online $tries || exit 0
    cat >&2 <<END
The program runs on the server, but https://$domain does not lead to it yet:
  $why
Where you manage the domain, make an $record record for $domain with the address of the server ($address), and take out others for that name, also $other records.
If there is a firewall in front of the server, it has to let ports 80 and 443 through.
If the domain is at Cloudflare, switch its proxy off for this name (DNS only) until this works. SERVER.md says how to switch it on again.
Then run this again, which also gets the certificate for HTTPS right away.
END
    exit 1
    ;;
  backup)
    send 0 "$tmp/half"
    echo "Saving it..."
    save "$more" || exit 1
    ;;
  restore)
    from="the backup $more"
    if [ -f "$more" ]; then
      from="the file $more"
      whole "$more" || stop "there is no whole backup of a database in $more."
    fi
    send 0 "$tmp/half"
    bring
    if [ -z "$more" ]; then
      echo "The backups of $domain, with the time in UTC:"
      as_root show 0 list "$domain" || exit 1
      echo "To put one back: ./oplang restore ${to[0]} $domain, and then the letters and digits in front of it."
      exit
    fi
    sure "$domain gets the data that is in $from. What it has up to then comes to this computer, and is not on the server any more. Everyone has to sign in again."
    if [ -f "$more" ]; then mkdir "$tmp/out"; cp "$more" "$tmp/out/saved"; send 0 "$tmp/out"; more=; fi
    as_root show 0 load "$domain" $more || exit 1
    echo "$domain has that data again."
    # Someone may only see now that it was the wrong one.
    bring
    ;;
  remove)
    send 0 "$tmp/half"
    sure "This takes $domain off ${to[0]}: its program, its settings and its database. Backups in another place stay there, and a last one comes to this computer."
    # First, or that last one would not have what people save while it is made.
    as_root show 0 shut "$domain" || exit 1
    bring
    code=0; save "$(copy_name last)" last || code=$?
    # 5: there is no program of it and no database, so there is nothing to save.
    case $code in
      0) copy=saved ;;
      5) copy= ;;
      *) stop "$domain has stopped, but what it has did not get here, so nothing was taken off the server. Run this again, or ./oplang deploy if it should go on." ;;
    esac
    as_root show 0 remove "$domain" $copy || stop "some of $domain can still be on the server, so run this again.${copy:+ Keep the file with the copy, because it has what is gone.}"
    echo "$domain is not on ${to[0]} any more."
    ;;
  move)
    [ "${to[0]}" != "${to[1]}" ] || stop "that is the same server twice."
    make 1
    send 0 "$tmp/half"
    echo "Copying what $domain has to the new server..."
    (umask 077; as_root on 0 keys "$domain" >"$tmp/keys.tar") || exit 1
    mkdir "$tmp/keys"; tar -xzmf "$tmp/keys.tar" -C "$tmp/keys" 2>"$tmp/said" || stop "not all of its settings got here. Is the disk of this computer full?"
    # Someone may be moving because that server got hacked. So nothing that it says
    # gets any further than this: no links, no other files, and below only addresses.
    [ -z "$(find "$tmp/keys" ! -type f ! -type d)" ] || stop "${to[0]} sends something that does not belong there."
    # What the file with settings does not mention stays as it is: the last one counts.
    for each in settings backup; do cat "$tmp/out/$each" >>"$tmp/keys/$each"; done
    for each in settings backup backup.key backup.key.pub certificates; do [ ! -e "$tmp/keys/$each" ] || cp -R "$tmp/keys/$each" "$tmp/out"; done
    send 1 "$tmp/out"
    # Straight from one to the other. That one looks whether all of it arrived.
    copy() { as_root on 0 save "$domain" | on 1 "sh -c 'umask 077; cat >${half[1]}/saved'"; }
    copy || exit 1
    as_root show 1 put "$domain" "$id" moving || case $? in 3) missing ;; *) exit 1 ;; esac
    said=$(as_root on 0 reach "$domain" "$(address 1)" "$id") || exit 1
    new=$(sed -n 's/^at //p' <<<"$said") old=$(sed -n 's/^visitor //p' <<<"$said")
    for each in "$new" "$old"; do fits "$each" '^[0-9a-fA-F.:]+$' || stop "${to[0]} does not say how the two servers get to each other."; done
    send 1 "$tmp/half"
    echo "Closing the site for the last copy..."
    otherwise="as_root show 0 open $domain"
    # If nothing is heard from this computer for that time, the site goes on by itself.
    as_root show 0 close "$domain" $((SECONDS * 2 + 300)) || exit 1
    copy || exit 1
    as_root show 1 take "$domain" "$old" || exit 1
    as_root show 0 leave "$domain" "$new" "$id" || exit 1
    otherwise=
    code=0; as_root show 1 stay "$domain" || code=1
    # Not what the old server says, because it could be someone else who answers there.
    new=$(address 1) there=$(address 1); [[ $new != *:* ]] || there="[$new]"
    online 5 || { code=1; echo "error: https://$domain does not lead to it: $why" >&2; }
    cat <<END
$domain is on ${to[1]} now. People who still come to the old server get there through that one.
Where you manage the domain, change its records that have the address of the old server ($(address 0)) to the new one ($new), also for www.$domain if there is one.
A day after that, take off what is left on the old server: ./oplang remove ${to[0]} $domain
END
    exit $code
    ;;
esac
exit
