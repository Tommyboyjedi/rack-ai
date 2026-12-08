# Prime-Brain

Prime-Brain uses the standard RackAI systemd Strata adapter and Shared Bridge
reservation flow. Its service ID is `prime-brain` and its model ID is
`qwen4-35b-a3b-ud-iq4_xs`. See the [runtime profile](../config/runtime/profiles/prime-brain.json)
and [engine configuration](../runtime_adapters/strata-prime-brain.json) for the
production arguments and SHA-256 pins.

The engine is the installed 0.1.76 CUDA 13 build used by Strata Terminal
0.2.28. It loads the existing UD-IQ4_XS pack, native and n-gram weights, expert
profile and MTP sidecar under `/srv/models/strata`. The adapter starts the
absolute engine path in offline mode. It uses a single text slot, INT8 KV,
131072 GPU-resident KV cells, a 4096-token prefill chunk, auto expert cache,
512 MiB VRAM reserve, 13056 MiB conversation cache and three MTP draft tokens
with a minimum probability of 0.5. The selected benchmark's launch log records
13312 MiB for the conversation cache. The production profile uses the
operator-specified 13056 MiB value.

RackAI supplies the GPU UUIDs in profile order. CUDA0 is physical GPU 2
(RTX 4060 Ti, layers 0–17), and CUDA1 is physical GPU 0 (RTX 4080 SUPER,
layers 18–39). Both devices are exclusive during the activation. The 46080 MiB
host charge leaves 8920 MiB under the 55000 MiB rack cap for compatible work on
GPU 1, subject to normal admission. The device allowances are 14500 MiB
and 15800 MiB respectively.

Chat Completions supports streaming. Exact prompt counting enforces the
1048576-token combined budget, including the requested output and the Strata
8-token reserve. The independent output ceiling is 65536 tokens. The existing
32 MiB scoped inference envelope, aggregate payload admission and runtime
response limit also apply. The model
can be selected using the existing Shared Bridge service controls. Agentic
coding qualification is separate from service activation.

## Installation

Install the existing `runtime_adapters/strata_*.py` adapter modules and the
Prime-Brain engine configuration into
`/srv/rack-ai/deployments/idle-runtime/adapters/prime-brain`. The host's system
Python supplies JSON Schema support. Copy the pinned `regex` package files
from the already installed
`/srv/comfyui/venv/lib/python3.14/site-packages/regex` into the adapter's
`regex/` directory, excluding bytecode. The adapter uses its own copy.

Append the profile to the operator-owned runtime configuration while preserving
the existing entries and validate it with `rack_ai_runtime validate`.
Use the existing qualification principal to acquire the unqualified profile
in an idle maintenance window. Record loaded model and context, physical GPU
placement, a short streamed completion and verified cleanup. Attach the
qualification evidence before promoting the live profile to qualified.
Then use the normal Bridge switch operation to verify discovery, acquisition,
a bounded Chat Completions response and release. Keep the prior selection,
unit configuration and runtime release available for rollback before making
Prime-Brain the default.
