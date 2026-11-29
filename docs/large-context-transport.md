# Scoped inference transport

The previous 1 MiB JSON limit rejected legitimate long agent histories before
model admission. Scoped Chat Completions, Responses and chat preflight use a
bounded 32 MiB envelope. Namespaced chat and Responses calls receive the same
bound on the runtime. HTTPS ingress retains its existing narrow route set;
preflight and namespaced access are not newly exposed there.

Control requests retain their existing bounds, as do voice registration and
image-profile byte/pixel/count constraints. The 1 MiB control limit remains
the reference for image-profile configuration validation. Requests with a
declared length at most 1 MiB retain the existing extraction limit. Larger
and unknown-length inference requests share two concurrent slots before JSON
extraction, held until the handler returns. This does not change model token
budgets or authorize additional services.

Active request payloads continue to be charged by their actual persisted
bytes against the existing aggregate payload budget. Do not inflate that
budget in proportion to the HTTP envelope. Admission may still reject work
when the existing aggregate resource envelope is exhausted.

## Rack-side rollout

Build and test against the exact deployed base in an isolated worktree.
Use the existing release mechanism and preserve the previous executable,
configuration and authority state. Do not restart an active reservation
without operator approval. Validate live inference through the normal Shared
Bridge route; use synthetic input, a bounded output, and never print scoped
capabilities or owner credentials.

The private HTTPS unit runs as its configured service user. Validate nginx
as that user (not as root) and use the systemd unit's reload operation;
root-level nginx validation can change temporary directory ownership.
Verify temporary directories are owned and writable by the service user,
with private permissions, before and after reload.

This change does not qualify every backend at 32 MiB. Backend-specific
request limits and exact preflight response sizes remain separate qualification
requirements. In particular, Strata's adapter has its own 1 MiB limit and
the existing protected response-byte ceiling is not changed. No live
large-context acceptance should be inferred from a fixture test.
