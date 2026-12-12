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
