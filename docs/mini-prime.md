# Mini-Prime

Install runtime_adapters/strata-mini-prime.json alongside the existing pinned
Prime-Brain adapter in /srv/rack-ai/deployments/idle-runtime/adapters/prime-brain.
Keep this file when refreshing the adapter. The services share the offline
Strata installation and Qwen4 weights. The engine log is ~/mini-prime-engine.log.
Only RackAI launches the adapter on loopback port 8102.

Append config/runtime/profiles/mini-prime.json once to the persistent operator
config, retaining all other entries on upgrades. Verify the ordered UUIDs
GPU-042e18f2-bf9f-c8f6-6975-6f25b15ac71c and
GPU-357ef569-8fac-7c7d-ee1c-51677efb174f before installation.
Use the Mini-Brain device allowances (15800 and 5700 MiB) for the observed
15324 and 4960 MiB. Charge 40960 MiB of host memory including headroom
over the observed system usage. Concurrent ComfyUI has not been validated.

Follow [Prime-Brain qualification](prime-brain.md#installation) for the new
tag. Back up the current config and disabled bridge state while idle, validate
each staged config with rack_ai_runtime validate and restart the user runtime
after each atomic installation. Attach managed qualification evidence before
setting qualified to true. Verify discovery, select mini-prime in Shared Bridge,
check the reservation and a short chat completion, then release and restore
the previous selection and enabled state. Preserve the default.

The 524288-token context allows 524279 input tokens with one output token.
Input plus requested output plus eight must fit. Output is capped at 65536.

To roll back, drain and cancel Mini-Prime through the owning controller.
When idle, restore the validated prior config (or remove only this profile
if other edits intervened), restart the runtime and verify bridge discovery.
Retain evidence and the current authority history.

See [Images and sampled video](prime-brain.md#images-and-sampled-video) for the
vision profile, request limits and qualification procedure shared by both
Prime services.
