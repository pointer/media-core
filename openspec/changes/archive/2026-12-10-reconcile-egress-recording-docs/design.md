# Design

## Context

See `proposal.md` for motivation. `docs/egress.md` describes the current room-composite Egress subset. The implementation is in `crates/server/src/egress_service.rs`, `egress.rs`, and `egress_worker.rs`; its jobs are in memory, outputs remain local to the node, and FFmpeg is an external runtime dependency. The automatic Ogg recorder is a separate workflow.

The other supplied documents include time-bound assessments and VisualTalk-specific integration decisions. Preserve useful historical context without presenting those assessments as the current MediaCore implementation state.

## Goals / Non-Goals

**Goals:**
- Establish a clear source of truth for current Egress behavior and limitations.
- Update status and capability claims in the roadmap, README, and related plans without erasing their historical or integration-specific value.
- Ensure deployment guidance reflects the external FFmpeg requirement and local-only Egress output.

**Non-Goals:**
- Change server behavior, Egress compatibility, output storage, or deployment images.
- Promise complete LiveKit Egress compatibility, durable job recovery, cluster routing, or object-storage upload.
- Rewrite VisualTalk product decisions as MediaCore requirements.

## Decisions

1. **Use `docs/egress.md` as the behavioral reference.** Update it only if source verification finds a discrepancy; summarize or link to it from broader documentation rather than duplicating the full support matrix.
   - Alternative: make the large implementation plan authoritative. Rejected because its proposed phases predate the implementation and mix MediaCore design with VisualTalk acceptance needs.
2. **Preserve time-bound documents as context, but label their status and date clearly.** Add concise current-state notes where their claims conflict with the current tree; retain VisualTalk-specific gates as integration guidance.
   - Alternative: delete or wholesale rewrite the plans. Rejected because they record useful rationale and test criteria that are not repository implementation claims.
3. **Describe recording as two separate workflows.** The automatic per-participant Ogg recorder and on-demand room-composite MP4 Egress have different triggers, output, storage, and lifecycle. Keep those boundaries explicit in `ROADMAP.md`, `README.md`, and deployment documentation.
4. **Do not imply production durability that is not implemented.** State that Egress jobs are in-memory and MP4 files stay on the owning node; document FFmpeg as an operator-provided dependency. Do not describe the Egress output as S3-backed.

## Risks / Trade-offs

- **A historical note can still be mistaken for current status** → label the assessment date and link to the current Egress guide.
- **Duplicated capability details can drift** → keep the support matrix in `docs/egress.md`; use short summaries and links elsewhere.
- **Deployment instructions may overstate what the image contains** → verify the Dockerfile and deployment docs before documenting how operators provide FFmpeg; describe the requirement without inventing a packaging method.

## Migration Plan

Documentation-only; no runtime migration or rollback is needed. Review the rendered diffs for historical context, capability boundaries, and unsupported Egress limitations before merging.

## Open Questions

None.
