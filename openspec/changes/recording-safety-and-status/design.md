# Design

## Context

See `proposal.md` for motivation and the capability specs for required behavior. Automatic recording is opened from the publisher track path and is started or ended with session lifecycle events. Egress receives publisher media separately and reports job results through `EgressInfo`; its existing `details` field is currently unused. `Room::to_proto` currently derives `active_recording` from Egress participants, which does not represent automatic recording or the actual Egress capture lifetime. The LiveKit client bundled with the front end already exposes the standard recording-status room event.

## Goals / Non-Goals

**Goals:**
- Keep encrypted payloads out of both recording pipelines before they reach a recorder or compositor.
- Preserve successful Egress outputs when clear media is usable, while making encrypted-track omissions visible to API clients.
- Derive the room status from all active recording sources and notify clients on state transitions.

**Non-Goals:**
- Decode or decrypt media, change recording formats, or alter room recording policy.
- Persist Egress job state or move Egress output storage.
- Introduce a new protocol field or recording endpoint.

## Decisions

1. **Filter encrypted tracks at each server-side capture boundary.** Check track encryption metadata before opening an automatic Opus/Ogg tap and before forwarding media into Egress capture. Treat any non-clear encryption mode as ineligible. Keep clear tracks independent so skipping one encrypted track does not interrupt other eligible tracks. This avoids relying on codec or payload inspection and ensures ciphertext is never handed to either encoder path. Alternatives considered: filtering in the Ogg/Egress workers, which is later than necessary and duplicates payload handling; rejecting recording for the entire room, which unnecessarily loses clear media.

2. **Represent partial Egress with existing result metadata.** Track whether encrypted tracks were omitted during a job. If usable clear media completes, keep the existing completed status and output result, and populate `EgressInfo.details` with a stable explanation that the output is partial because encrypted tracks were omitted. If no supported clear media can produce usable output, fail the job through the existing error/status fields and do not expose a successful output. This avoids a protobuf compatibility change. Alternatives considered: add a new status or protobuf field, which would require protocol generation and client rollout for information the existing details field can carry.

3. **Aggregate recording sources in room state.** Maintain active source identifiers in the room: the automatic session ID for policy-driven recording and the Egress job ID for each active capture. Derive `active_recording` from whether this set is non-empty. Add or remove a source at the corresponding recorder/capture lifecycle boundary and broadcast a standard `RoomUpdate` only when the derived value changes. This preserves a true status when overlapping sources stop independently and avoids relying on the lifetime of an Egress participant. Alternatives considered: a single boolean, which can be cleared incorrectly by overlapping jobs; deriving status from policy or participant presence, neither of which reliably tracks active capture.

4. **Use the standard client event for the visible indicator.** Subscribe to the LiveKit client's recording-status event in the front end and render or clear the room's recording indicator from its boolean value. Do not add a separate signaling message or infer status from local microphone/device state.

## Risks / Trade-offs

- [A recording lifecycle event is missed and leaves a source registered] → Make source updates idempotent and pair registration/removal at session and Egress lifecycle boundaries; test overlapping sources and failure/stop paths.
- [Clients may not render the optional partial-output explanation] → Keep the existing Egress status and file result valid, and include a clear human-readable reason in `details`; no client should interpret the completed status as proof that every source track was included.
- [Track encryption metadata may not be available at a capture call site] → Resolve it from the published-track metadata associated with the media section; do not infer clear media from codec or payload shape.

## Migration Plan

No persisted data migration is required. Deploy the server changes with the existing protocol, then deploy the front-end indicator. Older clients can continue to ignore room recording updates and Egress details. Rollback consists of reverting the server and front-end changes; no stored state requires cleanup.
