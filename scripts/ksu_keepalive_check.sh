#!/system/bin/sh
PKG="com.kernelpulse.rust"
STATE_FILE="/data/local/tmp/kernelpulse_batmon.json"
DAEMON_MODE="${1:-}"

run_once() {
  su -c "
    pm grant $PKG android.permission.POST_NOTIFICATIONS 2>/dev/null
    dumpsys deviceidle whitelist +$PKG 2>/dev/null
    cmd appops set $PKG RUN_IN_BACKGROUND allow 2>/dev/null
    cmd appops set $PKG RUN_ANY_IN_BACKGROUND allow 2>/dev/null
    am set-inactive $PKG false 2>/dev/null
    PID=\$(pidof \$PKG || true)
    echo "PID=\${PID:-NONE}"
    if [ -n "\$PID" ]; then
      echo -700 > /proc/\$PID/oom_score_adj 2>/dev/null || true
      renice -n -5 -p \$PID 2>/dev/null || true
      cat /proc/\$PID/oom_score_adj /proc/\$PID/status 2>/dev/null | grep -E 'oom_score_adj|State|voluntary_ctxt_switches|nonvoluntary_ctxt_switches'
    fi
    if [ -f '$STATE_FILE' ]; then
      ls -l '$STATE_FILE'
    else
      echo 'NO_STATE_FILE'
    fi
  "
}

if [ "$DAEMON_MODE" = "--daemon" ]; then
  while true; do
    run_once >/dev/null 2>&1 || true
    sleep 15
  done
else
  run_once
fi
