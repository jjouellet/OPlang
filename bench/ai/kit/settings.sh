# Which program this is. Read by the scripts next to it.
cd "$(dirname "$(readlink -f "$0")")"; here=$PWD; me=$(basename "$here")
. ./which.sh   # lang and port
url="postgres://$me:$me@oplang-ai-db:5432/$me"
more=(); while read -r n; do [ -z "$n" ] || more+=(-e "$n=$(printf %s "$me $n" | sha256sum | cut -c1-64)"); done < <(tr -d '\r ' 2>/dev/null < app/secrets.txt || true)
if [ $lang = op ]; then
  image=oplang; keep=(-v oplang-ai-build:/build -e "OPLANG_BUILD=/build/$me")
else
  image=node:22-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e; keep=(-v "$here/../.npm:/cache" -e npm_config_cache=/cache -e npm_config_update_notifier=false -e npm_config_fund=false)
fi
