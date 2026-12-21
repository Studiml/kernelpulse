#!/system/bin/sh
PKG="com.kernelpulse.rust"
ACTIVITY="android.app.NativeActivity"
STATE_FILE="/data/local/tmp/kernelpulse_batmon.json"
LOG_FILE="/data/local/tmp/kernelpulse_watchdog.log"
INTERVAL="${1:-10}"

log_msg() {
  echo "$(date '+%Y-%m-%d %H:%M:%S') $1" >> "$LOG_FILE" 2>/dev/null || true
}

apply_keepalive() {
  local pid="$1"
  pm grant "$PKG" android.permission.POST_NOTIFICATIONS 2>/dev/null || true
  dumpsys deviceidle whitelist +"$PKG" 2>/dev/null || true
  cmd appops set "$PKG" RUN_IN_BACKGROUND allow 2>/dev/null || true
  cmd appops set "$PKG" RUN_ANY_IN_BACKGROUND allow 2>/dev/null || true
  am set-inactive "$PKG" false 2>/dev/null || true
  if [ -n "$pid" ]; then
    echo -700 > "/proc/$pid/oom_score_adj" 2>/dev/null || true
    renice -n -5 -p "$pid" 2>/dev/null || true
  fi
}

log_msg "watchdog started interval=${INTERVAL}s"
while true; do
  PID=$(pidof "$PKG" 2>/dev/null || true)
  if [ -n "$PID" ]; then
    apply_keepalive "$PID"
  else
    if [ -f "$STATE_FILE" ] && grep -q '"enabled"[[:space:]]*:[[:space:]]*true' "$STATE_FILE" 2>/dev/null; then
      log_msg "PKG dead while enabled=true; relaunching"
      apply_keepalive ""
      monkey -p "$PKG" -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || true
    fi
  fi
  sleep "$INTERVAL"
done
