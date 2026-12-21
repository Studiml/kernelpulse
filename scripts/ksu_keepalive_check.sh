#!/system/bin/sh
PKG="com.kernelpulse.rust"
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
  dumpsys activity services | grep -iE 'kernelpulse|PulseForeground' -A 8 || echo 'NO_FG_SVC'
"
