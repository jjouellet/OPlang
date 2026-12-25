# The half of `./oplang deploy` that runs on your computer. The script ./oplang
# reads this file, and has `run` and `folder` for it. The other half is
# server.sh. It needs ssh, so it is not in Docker: your keys stay out of there.
usage="Usage: ./oplang deploy you@server yourdomain.com [folder]"
stop() { echo "error: $*" >&2; exit 1; }
[ $# = 3 ] || [ $# = 4 ] || stop "$usage"
[[ ${4:-.} != -* ]] || stop "$usage"
to=$2 domain=$(printf %s "$3" | tr A-Z a-z)
folder deploy "${4:-.}"
# These become a part of commands on the server.
[[ $to =~ ^[A-Za-z0-9_] ]] && [[ $domain =~ ^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]([a-z0-9-]{0,61}[a-z0-9])$ ]] && [ ${#domain} -le 200 ] || stop "$usage"
[ -d "$at" ] || stop "there is no folder $at."
for name in ssh tar curl; do command -v $name >/dev/null || stop "this needs $name on your computer."; done
kept_out_of_git "$at/.env.$domain"

tmp=$(mktemp -d)
# One connection for everything, so that nobody types a password more than once.
ssh=(ssh -o ControlMaster=auto -o ControlPath="$tmp/ssh" -o ControlPersist=20m)
trap '"${ssh[@]}" -O exit "$to" 2>/dev/null || true; rm -rf "${tmp:?}"' EXIT
echo "Looking at the server..."
said=$("${ssh[@]}" "$to" bash -s look <"$here/deploy/server.sh") || {
  [ $? != 127 ] || stop "this server has no bash. It has to be Debian 12 or newer, or Ubuntu 22.04 or newer."
  exit 1
}
read -r _ user kind <<<"$(grep '^oplang ' <<<"$said")"
[ -n "$kind" ] || stop "the server did not say what it is."
mine=$(docker image inspect -f '{{.Architecture}}' oplang)
case $mine/$kind in
  amd64/x86_64 | arm64/aarch64) ;;
  *) stop "this server has another kind of processor ($kind) than your computer ($mine), and programs are only built for the same kind so far." ;;
esac
as=() tty=()
if [ "$user" != 0 ] && ! "${ssh[@]}" "$to" sudo -n true 2>/dev/null; then
  [ -t 0 ] || stop "sudo wants your password on the server. Run this in a terminal of your own, or as root@..."
  tty=(-t)
fi
[ "$user" = 0 ] || as=(sudo)

echo "Checking, testing and building the program..."
(umask 077; mkdir "$tmp/out")
"${run[@]}" -v "$tmp/out":/out oplang deploy "$at" --site "$domain" -o /out || exit 1
cp "$here/deploy/server.sh" "$here/deploy/caddy.sources" "$tmp/out"
echo "Sending it..."
there=$(tar -C "$tmp/out" -czf - . | "${ssh[@]}" "$to" "sh -c 'd=\$(mktemp -d /tmp/oplang.XXXXXXXXXX) && tar -xzf - --no-same-owner -C \$d && echo \$d'" | tail -n 1)
[[ $there =~ ^/tmp/oplang\.[A-Za-z0-9]+$ ]] || stop "sending it did not work."
id=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
"${ssh[@]}" ${tty[@]+"${tty[@]}"} "$to" ${as[@]+"${as[@]}"} bash "$there/server.sh" put "$domain" "$id" || case $? in
  3) echo "Put it in the file $at/.env.$domain, with one line for each, like APP_NAME=value. Then run this again." >&2; exit 1 ;;
  # It runs, but nobody can get there yet.
  4) tries=1 ;;
  *) exit 1 ;;
esac

echo "Trying https://$domain..."
address=$(ssh -G "$to" 2>/dev/null | sed -n 's/^hostname //p')
try() { curl -sS -m 10 -H "Oplang-Deploy: $id" "$@" "https://$domain/" 2>&1 || true; }
for n in $(seq ${tries:-5}); do
  [ $n = 1 ] || sleep 2
  why=$(try)
  [ "$why" != "here $id" ] || { echo "https://$domain is online."; exit 0; }
  case $why in
    # A computer remembers for a while that there was no such name.
    *'(6)'*) [ "$(try --connect-to "::$address:")" != "here $id" ] || { echo "https://$domain is online. This computer does not know the address yet, which can take an hour."; exit 0; } ;;
  esac
done
case $why in curl:*) ;; *) why="another site answers there" ;; esac
cat >&2 <<END
The program runs on the server, but https://$domain does not lead to it yet:
  $why
Where you manage the domain, make an A record for $domain with the address of the server ($address), and take out others for that name, also AAAA records.
If there is a firewall in front of the server, it has to let ports 80 and 443 through.
Then run this again, which also gets the certificate for HTTPS right away.
END
exit 1
