#!/usr/bin/env bash
# Source this file after selecting Deep-Brain in the Shared-Bridge UI.
_rackai_deep_brain_env() {
  local directory resolved
  directory=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd) || return
  resolved=$(python3 - <<'PY'
import json
import sys
import urllib.request

origin = "https://gpurack.duckdns.org"
with urllib.request.urlopen(origin + "/bridge/reservation", timeout=15) as response:
    reservation = json.load(response)
if (reservation.get("state"), reservation.get("service"), reservation.get("model")) != (
    "ready", "deep-brain", "ornith-1.5-122b-ud-q3_k_xl"
):
    sys.exit("Select Deep-Brain in Shared-Bridge and wait for Ready before opening OpenCode.")
path = reservation["gateway_path"]
if not path.startswith("/scoped/") or not path.endswith("/v1"):
    sys.exit("Unexpected RackAI scoped gateway path.")
print(origin + path)
PY
  ) || return
  export RACKAI_DEEP_BRAIN_BASE_URL="$resolved"
  export RACKAI_OPENCODE_PLUGIN="file://$directory/rackai-idempotency.ts"
  export OPENCODE_CONFIG="$directory/deep-brain.json"
}
_rackai_deep_brain_env
