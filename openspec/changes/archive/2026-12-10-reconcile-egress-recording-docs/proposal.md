# Proposal

## Why

Several repository documents describe Egress as absent, while the current server implements room-composite MP4 Egress. The mismatch obscures what is already usable, what deployment requires, and which recording gaps remain; align the documentation before using these plans to guide further work.

## What Changes

- Treat `docs/egress.md` as the current reference for supported Egress behavior and operational limits.
- Update the Egress implementation plan and source/adoption reviews to distinguish delivered behavior from deferred capabilities, retaining historical VisualTalk-specific context where useful.
- Correct the roadmap and README so automatic per-participant Ogg recording is distinguished from room-composite MP4 Egress, including FFmpeg and local-storage requirements.
- Make no application behavior, API, or dependency changes.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

None. This is a documentation-only change; no system behavior requirements change.

## Impact

Documentation: `ROADMAP.md`, `README.md`, `deploy/README.md`, `docs/egress.md`, `docs/mediacore-egress-implementation-plan.md`, `docs/mediacore-source-review-analysis.md`, and `docs/mediacore-adoption-roadmap.md`. No runtime code, API contract, or dependency changes.
