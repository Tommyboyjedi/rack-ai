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

## Images and sampled video

The Prime vision profiles for both prime-brain and mini-prime enable the
installed Qwen4 projector and bundled Strata CPU image encoder. They accept
up to two PNG, JPEG, WebP, GIF or BMP images in user-message image_url content
parts. Use inline base64 data URLs. Each image can contain up to 256 KiB of
decoded data and 262,144 pixels. The pixel limit keeps CPU encoding within
the existing preflight timeout. The scoped gateway still enforces the
request and combined context limits. The CPU encoder returns the number of
tokens in its actual embeddings and caches those embeddings for generation.

For video, run the frame sampler on the client with FFmpeg and FFprobe on its
PATH. It sends a visual sample at one quarter and three quarters of the clip
in chronological order. Audio and the portion of the video between the frames
are outside this interface.

```bash
python3 tools/media/video_chat.py clip.mp4 "Describe what changes between the frames." >request.json
curl --fail-with-body --header 'Content-Type: application/json' \
  --header "Idempotency-Key: $REQUEST_ID" --data-binary @request.json "$CHAT_COMPLETIONS_URL"
```

Set CHAT_COMPLETIONS_URL to the scoped URL in the Ready Shared Bridge
reservation for the intended service. Use a fresh REQUEST_ID for each new
request. The sampler uses only local files and produces the same inline JPEG
parts accepted by the image interface.

Install the vision adapter and both Strata configs in the separate
adapters/prime-vision directory referenced by the profiles. Reuse the pinned
regex package from the existing Prime adapter and the Pillow environment used
by Dual-Brain. Keep the previous adapter and runtime release for rollback.
The profile changes require the RackAI runtime that recognizes the recorded
encoder protocol. Validate the runtime configuration and qualify the updated
profiles through managed reservations before advertising vision. For each
profile, verify a text completion, two distinguishable images, agreement
between preflight and reported prompt usage, a response from two sampled video
frames, and the release of the encoder and GPUs. Review memory high-water
marks with the CPU encoder loaded.
