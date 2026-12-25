#!/bin/bash
# On GitHub's throwaway Macs only: opens UTM and answers macOS's question for this job.
[ -n "${GITHUB_ACTIONS:-}" ] || exit 1
xattr -dr com.apple.quarantine /Applications/UTM.app || true
open /Applications/UTM.app; sleep 10
(osascript -e 'with timeout of 60 seconds' -e 'tell application "UTM" to get UTM version' -e 'end timeout' || true) &
sleep 6
osascript -e 'tell application "System Events" to tell process "UserNotificationCenter" to click button "Allow" of window 1' || true
wait
