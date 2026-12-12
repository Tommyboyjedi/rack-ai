# Inference response budget repair

## Evidence and objective

On 2026-12-12, eleven distinct Prime-Brain inference invocations failed with `backend_response_oversized`, propagated through the Shared Bridge as HTTP 409, causing delegated work to fail. The deployed release was `72bdad790f13` (PR #79). Its production configuration set `limits.max_response_bytes` to 3 MiB. In `backend.rs`, the backend HTTP response body is bounded before protocol parsing; `inference.rs` assigns the configured allowance to ordinary LLM invocations, and `capacity.rs` rejects configuration above 4 MiB. SSE framing counts toward the bound when present, but its contribution to the observed failures has not been measured.

## Required change

Support a configurable 32 MiB (33,554,432 bytes) production LLM inference response allowance, preserving a finite enforced bound. Verify the current main implementation and determine the smallest correct changes. Respect `AGENTS.md` and `docs/resource-accounting-retirement-policy.md`. Keep active authority, essential payload storage and optional diagnostics separate; preserve admission, concurrency, cleanup, authentication, fencing and recovery behavior. Do not silently truncate responses or discard reasoning, tool calls, usage or protocol metadata. Preserve streaming and non-streaming contracts and existing speech/workspace-specific allowances. Keep unrelated retention/diagnostic limits unchanged unless a directly necessary dependency is demonstrated and documented. Do not change model parameters, routing, Hermes, Headroom or HappieChappie.

## Acceptance

- Configuration supports the intended 32 MiB allowance and rejects invalid/excessive values. Ensure repository configuration and deployment instructions are consistent.
- Demonstrate successful large responses above the previous 3/4 MiB boundaries for applicable streaming and non-streaming paths, including intact reasoning/tool calls and usage metadata; validate the new boundary and deterministic rejection above it without silent truncation.
- Demonstrate subsequent inference succeeds after oversized-response rejection and concurrent execution does not regress; verify payload accounting, history retirement and existing recovery guarantees.
- Run relevant existing and new tests locally; report commands, results, limitations, and estimated storage/buffering impact. Prefer deterministic fixtures rather than live expensive inference.
- Keep changes on this PR branch, ready for independent review. No merge, live configuration changes, production deployment, service restarts, or hosted inference. Document a safe deployment and rollback procedure for subsequent approval.

## Configuration and resource accounting

The receiver accepts `limits.max_response_bytes` from 1,024 through 33,554,432 bytes. The deployment example explicitly sets 32 MiB. An omitted setting still defaults to 3 MiB and accepted calls retain their recorded bound. The limit applies to the upstream HTTP response body before parsing, including SSE framing. The receiver reads at most the frozen bound plus one byte and rejects a body larger than the bound. Input-token preflight still has a ceiling of 4 MiB, and uses the configured value when lower.

Each pending call accounts for its stored request and a response commitment of `2 × response_bytes + 4,096`, or the actual stored result if larger. This allows for the existing JSON encoding of the raw protocol response. At 32 MiB, that commitment is 64 MiB + 4 KiB per ordinary inference call, up from 6 MiB + 4 KiB. With the example's 32 pending calls and four dispatch workers, the aggregate active payload allowance is about 2.03 GiB, including request allowance and completion headroom. It is a logical admission budget. Filesystem capacity must cover essential payloads, temporary writes and the separate retained archive. The existing 30 MiB compact-authority admission ceiling and 14-day post-closure retention policy still apply.

Four simultaneously dispatched calls can hold about 128 MiB of raw body data, up from 12 MiB at 3 MiB per call. Peak receiver RSS will also include allocation overhead, parsing, serialization, result hydration, and concurrent client delivery or replay. The SSE path buffers and validates the stream before returning it. Local fixtures do not measure production RSS, latency or archive growth, or establish how much SSE framing contributed to the incident.

## Deployment and rollback

1. After review and operator approval, confirm the active release and configuration for the user unit `rack-ai-runtime.service`. The documented configuration path is `/srv/rack-ai/deployments/idle-runtime/config.json`. Check host RAM, filesystem headroom and archive growth against representative concurrency and response sizes.
2. Gate all new admission paths and let accepted work finish. Reconcile reservations, verify closure and confirm no unresolved Started/Uncertain effects before switching the receiver. After quiescence, take a permission-preserving, checksum-verified backup of the configuration and authority. Prepare the reviewed immutable release, set only `limits.max_response_bytes` to `33554432` in a staged copy of the active config, and run the reviewed binary's `validate` command on that copy before activation.
3. Activate the reviewed release and staged configuration together through the receiver's service procedure. Before reopening general admission, verify readiness and run approved end-to-end streamed and non-streamed calls through Shared Bridge, including reservation ownership checks and verified release. Monitor oversized-response failures, active-payload refusals, authority size, receiver RSS, free disk and archive growth as traffic resumes.
4. To roll back, gate new admission and reconcile or drain accepted calls under their frozen limits. Restore `3145728` in the active configuration. If needed, then restore the preceding receiver release with its compatible config. Reuse the canonical authority and payload/archive directories so completed work stays replayable. Verify readiness, retained result lookup and a fresh ordinary call before reopening admission.
