# Tasks

## 1. Encrypted Media Handling

- [ ] 1.1 Reject encrypted tracks before opening automatic Opus/Ogg taps, and add a focused test showing encrypted audio is skipped while eligible clear tracks remain recordable; verify with `cargo test -p mediacore-server`.
- [ ] 1.2 Exclude encrypted tracks before Egress capture, track omissions per job, report usable partial output through `EgressInfo.details`, and fail jobs with no usable clear media; add mixed-track and no-clear-media tests and verify with `cargo test -p mediacore-server`.
- [ ] 1.3 Update `docs/egress.md` to document encrypted-track omission, partial-result details, and failure when no clear media is recordable; verify the documented behavior matches the Egress tests.

## 2. Recording State Signaling

- [ ] 2.1 Track active recording sources in room state, derive `active_recording` from the source set, and broadcast `RoomUpdate` only on state transitions; add tests for overlapping sources and verify with `cargo test -p mediacore-room`.
- [ ] 2.2 Connect automatic-session and Egress capture start/stop lifecycles to room recording sources; add tests for each lifecycle and verify with `cargo test -p mediacore-server`.

## 3. Front-End Status

- [ ] 3.1 Subscribe to the LiveKit recording-status event and display or clear a visible room recording indicator; verify the asset parses with `node --check crates/front/assets/app.js` and exercise both status values in the front end.
- [ ] 3.2 Document the standard room recording status and its scope in the relevant user-facing recording documentation; verify the documentation agrees with the room-state behavior and capability spec.

## 4. Integration Verification

- [ ] 4.1 Run `cargo test -p mediacore-room -p mediacore-server -p mediacore-front`, `node --check crates/front/assets/app.js`, and `git diff --check`; confirm all targeted tests, syntax validation, and whitespace checks pass.
