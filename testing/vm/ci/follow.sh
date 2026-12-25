#!/bin/bash
# follow.sh MINUTES NAME : prints the Linux VM's console until Still runs in it or time is up.
cd "$(dirname "$0")"
tty=$(osascript -e 'tell application "UTM" to return address of serial port 1 of virtual machine named "Still on Linux"') || true
echo "serial: $tty"; cat "$tty" > "/tmp/$2.log" 2>/dev/null & cat=$!
for i in $(seq 1 "$1"); do
  sleep 60; echo "--- minute $i"; tail -c 900 "/tmp/$2.log" | tr -d '\r' | tail -4
  utmctl exec "Still on Linux" --cmd /usr/bin/pgrep -x Still 2>/dev/null | grep -q '[0-9]' && { echo STILL_OPEN; sleep 45; break; }
  [ $((i % 8)) != 0 ] || ./shot.sh "$2$i"
done
./shot.sh "$2"; kill $cat
grep -a -i "still-linux\|datasource\|cidata" "/tmp/$2.log" | head -8 | cut -c1-200
exit 0
