# Deep-Brain on RackAI

The logical service is `deep-brain`. Its first model is
`ornith-1.5-122b-ud-q3_k_xl` on PolyStrata revision
`42e489d145aaf4430b54f2c58679be27d45faf17`.

Register `config/runtime/profiles/deep-brain.json` in the administrator
runtime config's `profiles` array. Install `runtime_adapters/polystrata-ornith.json`
at the profile's pinned config path. On a new deployment, seed its private
`expert-profile.txt` from the installed Ornith pack. PolyStrata updates the
private copy during inference. The model shards, executable, tokenizer, launch
configuration and runtime files are checked independently of that learned state.

The standard RackAI systemd driver owns the backend and its cgroup. It passes
the reservation's GPU UUIDs, sets the host memory ceiling, disables swap for
the unit, and cleans up the cgroup and GPU claim on release or failure.
PolyStrata's device numbering is checked against the ordered grant before
launch. Readiness checks the owned listener, loaded model, context window,
single serving slot, disabled vision and observed GPU ownership.

| Resource | Published setting |
| --- | ---: |
| RTX 4080 SUPER, physical index 0 | 15,800 MiB, exclusive GPU claim |
| RTX 4060 Ti, physical index 2 | 15,800 MiB, exclusive GPU claim |
| Host memory | 55,000 MiB reservation and cgroup hard ceiling |
| Hosted service swap | 0 |
| Configured context | 131,072 tokens |
| Published client input / output limits | 98,304 / 32,768 tokens |
| Inference concurrency | 1 |

PolyStrata checks the formatted prompt against its actual context. RackAI
applies its configured output cap. This profile has no exact RackAI input
preflight endpoint. A configured context window gives an engine limit. It
does not establish which input and output lengths have completed under load.

## OpenCode

Select `deep-brain` in the
[Shared-Bridge console](https://gpurack.duckdns.org/bridge/) and wait for Ready.
On a tailnet-connected machine, keep the three files in
`config/runtime/opencode` together, then source the helper from a shell:

```bash
source /path/to/config/runtime/opencode/deep-brain-env.sh
opencode
```

The helper reads the current bridge capability and exports
`RACKAI_DEEP_BRAIN_BASE_URL` as
`https://gpurack.duckdns.org/scoped/<reservation>/<capability>/v1`.
The exact provider/model is
`rackai-deep-brain/ornith-1.5-122b-ud-q3_k_xl`.
`rackai-idempotency.ts` adds a unique `Idempotency-Key` per inference request.
The capability URL authorizes inference and should be kept private. Source
the helper again and restart OpenCode after a reservation is released,
preempted or expires. The RackAI gateway delivers OpenAI-compatible buffered
SSE. OpenCode executes tools locally.

On PowerShell, enter the directory containing the three files and run:

```powershell
$selection = Invoke-RestMethod 'https://gpurack.duckdns.org/bridge/reservation'
if ($selection.state -ne 'ready' -or $selection.service -ne 'deep-brain') {
    throw 'Select deep-brain in Shared-Bridge and wait for Ready.'
}
$env:RACKAI_DEEP_BRAIN_BASE_URL = 'https://gpurack.duckdns.org' + $selection.gateway_path
$env:RACKAI_OPENCODE_PLUGIN = ([uri](Join-Path $PWD 'rackai-idempotency.ts')).AbsoluteUri
$env:OPENCODE_CONFIG = Join-Path $PWD 'deep-brain.json'
opencode
```

Use the bridge's Release control when finished. RackAI handles lease closure,
drain and physical cleanup. The PolyStrata port is loopback-only. No client
configuration should use it for inference.

## Evidence

GPU Rack evidence lives in
`/srv/rack-ai/deployments/idle-runtime/evidence/deep-brain-20261127/`.
Recorded evidence includes RackAI chat and benchmark results, per-second
host and GPU samples, and the bridge and OpenCode checks.

The qualifying activation ran three consecutive reasoning completions, one
streamed function call, and a 4,096-token generation at 34.2 tokens/s.
The deployed profile handled a 2,048-token generation at 32.4 tokens/s
and returned the correct marker with 16,039 prompt tokens and 12 generated
tokens. The full 131,072-token window has not been exercised.

OpenCode 1.19.6 completed a streamed client-side `read` tool round trip via
the private Shared-Bridge capability and returned the exact fixture marker.
The managed activation released its listener and both GPU allocations after
the test. The longer failure-injection check was stopped after client acceptance.

With the Ornith file cache initially evicted, the deployed cgroup reached
54,997.48 MiB. Sampled anonymous and file-cache peaks were 2,663.83 MiB and
52,878.96 MiB. The warm qualification reached 13,706.68 MiB of cgroup memory.
Peak observed VRAM across the two runs was 15,140 MiB on the RTX 4080 SUPER
and 15,072 MiB on the RTX 4060 Ti. Samples reported zero unit swap and zero OOM
kills. RackAI reserves 15,800 MiB on each exclusive GPU and applies the 55,000 MiB
cgroup ceiling to contain reclaimable cache and process memory.

The last manual Ornith engine log records exit code 0. The source of the stop
signal is unknown. The RackAI activation is owned by the systemd user manager
and outlives the interactive terminal.

The focused runtime tests passed. The workspace run encountered the existing
JCode long-`TMPDIR` socket test failure, reproduced separately on the baseline.

## Deployment and rollback

The running release and its matching recovery helper are under
`deployments/idle-runtime/releases/deep-brain-20261127/`.
The systemd user override is
`rack-ai-runtime.service.d/zzzzzzz-deep-brain.conf`.
The operator resource recovery binding in
`/srv/rack-ai-media/state/resource-recovery.json` pins both the release's
runtime and its matching recovery helper. ComfyUI model and receiver
configuration remain at their existing versions.

For a rollback, release Deep-Brain in Shared-Bridge and wait for the GPU
claims to clear. Restore `config.before.json` and
`resource-recovery.before.json` from
`deployments/idle-runtime/deep-brain-integration/`, remove the Deep-Brain
systemd override, reload the user systemd manager, and restart
`rack-ai-runtime` and `rack-ai-media-pr24` while idle.
