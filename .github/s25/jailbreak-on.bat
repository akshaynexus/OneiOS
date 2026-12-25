@echo off
cd /d "%~dp0"
if not exist oneios-jailbreak-s25.tar.gz (
  echo Put oneios-jailbreak-s25.tar.gz next to this file first.
  pause
  exit /b 1
)
if not exist phone-logs mkdir phone-logs
adb wait-for-device
adb push s25.sh /data/local/tmp/s25.sh || goto end
adb push oneios-jailbreak-s25.tar.gz /data/local/tmp/oneios-jailbreak-s25.tar.gz || goto end
adb shell "su -c 'sh /data/local/tmp/s25.sh jailbreak-on /data/local/tmp/oneios-jailbreak-s25.tar.gz'"
adb shell rm -f /data/local/tmp/s25.sh /data/local/tmp/oneios-jailbreak-s25.tar.gz
:end
pause
