# Proposal

## Why

The recording paths do not consistently distinguish encrypted media from ordinary codecs, and clients do not receive a truthful standard recording indicator for server-side recording. Prevent misleading or unusable recordings and make recording state visible before expanding the audio/video feature.

## What Changes

- The automatic per-participant Ogg recorder skips encrypted tracks without stopping eligible clear tracks.
- Room-composite Egress omits encrypted tracks and marks usable output as partial; if no recordable clear media remains, it fails explicitly rather than producing a misleading empty file.
- Publish standard LiveKit `active_recording` room updates for policy-driven recording and active Egress capture, and show that state in the MediaCore front end.
- Add focused tests for encrypted-track handling, partial Egress results, recording-state transitions, and truthful failure behavior.

## Capabilities

### New Capabilities

- `encrypted-media-recording`: Define how automatic Ogg and room-composite Egress handle encrypted tracks and partial or unavailable output.
- `recording-status`: Publish and display truthful recording state using the standard LiveKit room status signal.

### Modified Capabilities

None.

## Impact

Server recording and capture paths in `crates/server/src/peer.rs`, `recording.rs`, and the Egress modules; room state and `RoomUpdate` signaling in `crates/room`; Egress result metadata; the demo front end in `crates/front`; and focused unit/integration tests. No new endpoint or dependency is intended.
