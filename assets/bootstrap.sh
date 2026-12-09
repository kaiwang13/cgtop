# cgtop bootstrap: fed to `sh -s` on the server (placeholders filled in by src/collector.rs).
CT_INTERVAL=@IV@; export CT_INTERVAL
CT_PAYLOAD=@PAYLOAD@; export CT_PAYLOAD
if [ "@SH@" != 1 ]; then
  for p in python3 python /usr/libexec/platform-python; do
    if command -v "$p" >/dev/null 2>&1; then
      exec "$p" -E -s -u -c 'import base64,os;exec(base64.b64decode(os.environ.pop("CT_PAYLOAD")))'
    fi
  done
fi
unset CT_PAYLOAD
# ---- no python on this host: minimal POSIX sh collector (no per-core data) ----
S=$(command -v nvidia-smi 2>/dev/null)
[ "$CT_NOGPU" = 1 ] && S=""
gn=""
[ -n "$S" ] && gn=$("$S" --query-gpu=name --format=csv,noheader 2>/dev/null | awk '{gsub(/["\\]/,""); printf "%s\"%s\"", (NR>1?",":""), $0}')
printf '@CT {"t":"h","v":1,"host":"%s","ncpu":%s,"kernel":"%s","py":""}\n' "$(uname -n)" "$(grep -c '^processor' /proc/cpuinfo)" "$(uname -r)"
read -r _c u n s i w q x st _r < /proc/stat
pt=$((u+n+s+i+w+q+x+st)); pi=$((i+w)); first=1
sleep 0.3 2>/dev/null || sleep 1
while :; do
  read -r _c u n s i w q x st _r < /proc/stat
  t=$((u+n+s+i+w+q+x+st)); id=$((i+w)); dt=$((t-pt)); di=$((id-pi)); pt=$t; pi=$id
  c=0; [ "$dt" -gt 0 ] && c=$(( 1000*(dt-di)/dt ))
  mt=0; ma=""; mf=0; mb=0; mc=0; swt=0; swf=0
  while read -r k v _u; do
    case "$k" in MemTotal:) mt=$v;; MemAvailable:) ma=$v;; MemFree:) mf=$v;; Buffers:) mb=$v;; Cached:) mc=$v;; SwapTotal:) swt=$v;; SwapFree:) swf=$v;; esac
  done < /proc/meminfo
  [ -z "$ma" ] && ma=$((mf+mb+mc))
  sm=null
  set -- $(df -Pk /dev/shm 2>/dev/null | awk 'NR==2{print $2, $3}')
  [ $# -eq 2 ] && sm="[$(($1*1024)),$(($2*1024))]"
  read -r l1 l5 l15 _r < /proc/loadavg
  read -r up _r < /proc/uptime
  g=""
  [ -n "$S" ] && g=$("$S" --query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,power.limit,fan.speed --format=csv,noheader,nounits 2>/dev/null | awk -F', *' 'function n(v){return (v ~ /^[0-9.]+$/) ? v+0 : "null"} {printf "%s[%d,%s,%s,%s,%s,%s,%s,%s,null]", (NR>1?",":""), NR-1, n($1), n($2), n($3), n($4), n($5), n($6), n($7)}')
  e=""; [ "$first" = 1 ] && e=",\"gn\":[$gn],\"gb\":\"${S:+nvidia-smi}\""; first=0
  printf '@CT {"t":"d","cpu":%d.%d,"mem":[%s,%s,%s,%s],"shm":%s,"load":[%s,%s,%s],"up":%s,"gpus":[%s]%s}\n' $((c/10)) $((c%10)) $((mt*1024)) $(((mt-ma)*1024)) $((swt*1024)) $(((swt-swf)*1024)) "$sm" "$l1" "$l5" "$l15" "${up%.*}" "$g" "$e" || exit 0
  sleep "$CT_INTERVAL" 2>/dev/null || sleep 1
done
