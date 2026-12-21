#!/system/bin/sh
PKG="com.kernelpulse.rust"
su -c "
  pm grant $PKG android.permission.POST_NOTIFICATIONS 2>/dev/null
  dumpsys deviceidle whitelist +$PKG 2>/dev/null
  cmd appops set $PKG RUN_IN_BACKGROUND allow 2>/dev/null
  cmd appops set $PKG RUN_ANY_IN_BACKGROUND allow 2>/dev/null
  ps -A | grep -iE 'kernelpulse|pulse' || echo 'NO_KP_PROC'
  dumpsys activity services | grep -iE 'kernelpulse|PulseForeground' -A 8 || echo 'NO_FG_SVC'
"
