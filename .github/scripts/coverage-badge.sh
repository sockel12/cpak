#!/bin/sh
# Prints the data of a shields.io endpoint badge for a coverage percent.
#
#   coverage-badge.sh <percent>
set -eu

percent=$1
if [ "$percent" -ge 90 ]; then color=brightgreen
elif [ "$percent" -ge 80 ]; then color=green
elif [ "$percent" -ge 70 ]; then color=yellowgreen
elif [ "$percent" -ge 60 ]; then color=yellow
elif [ "$percent" -ge 50 ]; then color=orange
else color=red
fi
printf '{"schemaVersion":1,"label":"coverage","message":"%s%%","color":"%s"}\n' "$percent" "$color"
