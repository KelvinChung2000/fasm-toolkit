#!/usr/bin/env bash
set -euo pipefail

input=$(mktemp)
trap 'rm -f "$input"' EXIT
printf "a[3:0] = 4'b1010\n" >"$input"

"$@" --help >/dev/null
actual=$("$@" canonicalize "$input" | tr -d '\r')
diff <(printf 'a[1]\na[3]\n') <(printf '%s\n' "$actual")
