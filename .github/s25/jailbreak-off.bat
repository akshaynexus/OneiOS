@echo off
cd /d "%~dp0"
if not exist phone-logs mkdir phone-logs
adb wait-for-device
adb push s25.sh /data/local/tmp/s25.sh || goto end
adb shell "su -c 'sh /data/local/tmp/s25.sh jailbreak-off'"
adb shell rm -f /data/local/tmp/s25.sh
:end
pause
