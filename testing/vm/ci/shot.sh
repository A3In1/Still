#!/bin/bash
# Prints a small picture of the screen into the job log.
screencapture -x "$1.png" || exit 0
sips -s format jpeg -s formatOptions 45 -Z 900 "$1.png" --out "$1.jpg" >/dev/null
echo "SHOT $1"; base64 -i "$1.jpg" | fold -w 3000; echo "ENDSHOT"
