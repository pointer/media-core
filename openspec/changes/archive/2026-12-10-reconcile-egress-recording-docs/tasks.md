# Tasks

## 1. Verify the Current Egress Contract

- [x] 1.1 Cross-check the documented routes, methods, authorization, codecs, output limits, job lifecycle, and storage behavior against the server implementation; record any discrepancies in the docs edits and verify each against source.
- [x] 1.2 Check the Dockerfile and deployment guidance for FFmpeg packaging; document only verified operator requirements and confirm the wording matches the image contents.

## 2. Align Current Project Documentation

- [x] 2.1 Update `docs/egress.md` only where source verification finds a mismatch; verify every support claim against the Egress service and worker.
- [x] 2.2 Update `README.md` and `deploy/README.md` to distinguish automatic Ogg recording from room-composite MP4 Egress and link to the Egress guide; verify the described endpoints and FFmpeg/local-storage constraints.
- [x] 2.3 Update `ROADMAP.md` so its recording gap descriptions distinguish the existing Egress path from gaps in automatic per-participant recording; verify no statement says video recording is wholly absent.

## 3. Reconcile Historical and Integration Plans

- [x] 3.1 Update `docs/mediacore-egress-implementation-plan.md` with an accurate implemented/limited status and identify deferred work; verify its supported-method summary matches `docs/egress.md`.
- [x] 3.2 Add dated current-state notes to `docs/mediacore-source-review-analysis.md` and `docs/mediacore-adoption-roadmap.md`, preserving VisualTalk-specific history while correcting claims about Egress being absent; verify historical notes remain clearly dated and scoped.
- [x] 3.3 Review all changed documentation together for consistent boundaries, links, and claims about persistence, local files, FFmpeg, and unsupported Egress features; verify with targeted searches for stale statements.
