# VisualTalk — mediacore SFU adoption roadmap

Companion to `docs/decisions/0010-mediacore-sfu.md`. The ADR records the
*why*; this file records the *how and when*. Work top to bottom; each phase has
a gate that stops the next one until it passes.

Source of truth for mediacore's own state is its published `ROADMAP.md`
(checked against commit `d6cfa79`; **re-pinned to `aaf0b74` by the 2026-12-07
desk reassessment below — the spike must run against `aaf0b74` or later**).
This file describes the **VisualTalk-side** work and the points where
mediacore's roadmap gates us.

**How to use this file.** Tick `[x]` as items land. Items marked **BLOCKER**
stop a phase; the rest are quality gates. Write failures in the notes table at
the bottom — a failing item with its exact error is worth more than a pass.
Estimates are in working days.

**Current-state note (2026-12-10):** The revision-pinned assessments below
predate the Egress implementation in the current MediaCore repository. Their
VisualTalk integration gates remain useful, but Egress absence and audio-only
fallback statements are historical; see the 2026-12-10 addendum before acting
on those phases.

---

## Phase 0 — Spike (1 week) — go/no-go

Stand mediacore up locally and prove the protocol-compatibility claim against
our own client and token path. This phase is the gate for everything else; if
it fails, the decision in ADR 0010 falls back to self-hosted LiveKit.

Setup:

1. Obtain the mediacore Docker image / compose stack from GlobalArt.
2. Bring it up alongside coturn on this Mac (mediacore ships no TURN yet, so
   loopback/LAN only for the spike).
3. Generate a mediacore API key/secret and a room.

| # | Test | Steps | Expected | Pass |
|---|---|---|---|---|
| P0-1 | **BLOCKER** JWT accepted | Join from `pnpm desktop` with `Settings → LiveKit` pointed at mediacore, using a token minted by `src-tauri/src/token.rs` unmodified | Room joins; `livekit-client@2.23` connects | ☐ |
| P0-2 | **BLOCKER** Audio | Two participants (Mac + phone on LAN) | Both hear each other | ☐ |
| P0-3 | **BLOCKER** Video | Both publish camera | Each sees the other's video; tile renders | ☐ |
| P0-4 | Screenshare | One participant shares screen | Other sees it; `get_active_screen_share` path works | ☐ |
| P0-5 | Data channel | Send a chat message (Rust `chat.rs` → data channel) | Receives on the other side | ☐ |
| P0-6 | Simulcast layer switch | One participant on WiFi, one deliberately throttled | Layer steps down; no freeze (see mediacore roadmap "picture stops freezing" item) | ☐ |
| P0-7 | Recording | Press Record | An `.ogg` lands in the configured S3 bucket (audio only — expected) | ☐ |
| P0-8 | Egress compatibility | Exercise VisualTalk's start/stop/list calls against MediaCore with FFmpeg configured | MP4 completes and lists successfully; unsupported or unavailable FFmpeg fails explicitly; output is local, not S3 | ☐ |
| P0-9 | Disconnect | Kill mediacore mid-call | `disconnectReasons.js` shows words, not a bare code | ☐ |
| P0-10 | **BLOCKER** Media E2EE round-trip | Two participants with Pro media E2EE active (ADR 0012) through mediacore | Encrypted audio + video round-trip; capability badge shows encrypted; no plaintext fallback | ☐ |
| P0-11 | Simulcast under SFrame | P0-10 room, one participant deliberately throttled | Layer steps down on encrypted streams; no freeze, no keyframe storm | ☐ |
| P0-12 | E2EE recording honesty | Room recording policy on (or Record pressed) in an E2EE room | mediacore refuses the tap (`encryption != None`); UI badges "not recorded"; no silent empty Ogg in S3 | ☐ |
| P0-13 | Moderation alias | Organizer mute/remove (`hostcontrols.rs`) against mediacore | `twirp.livekit_alias` enabled; `/twirp/livekit.RoomService/*` calls succeed | ☐ |
| P0-14 | Relay path | Two devices, direct UDP blocked, bundled relay enabled (`f6ea13c`) | Media flows via the relay; client learns the relay address from signalling (`841369f`) | ☐ |

**Gate 0:** P0-1, P0-2, P0-3 pass, plus P0-10 once Pro media E2EE ships
(ADR 0012). If P0-1 fails, mediacore's protocol has drifted from
`livekit-protocol@0.8` — stop, fall back to self-hosted LiveKit.
Estimated: ~5 days.

---

## Phase 1 — Desktop recording rework (original proposal; re-evaluate)

This phase was drafted when the Egress service was absent. The current MediaCore
repository provides a Twirp room-composite MP4 subset, but this roadmap records
no VisualTalk interoperability result. Re-run P0-8 and decide whether the MP4
path, the original audio-only fallback, or a combination is appropriate before
scheduling the checklist below.

- [ ] `src/lib/useRecording.js`: branch on the active SFU. For mediacore, the
  "Record" button records **meeting audio** and states so in the UI; it does
  not call `invoke("start_room_egress")`.
- [ ] `useRecording.js`: keep the `MediaRecorder` local path for video, labelled
  as a local recording (per-client, not composited).
- [ ] ADR 0012 alignment: in E2EE rooms mediacore's native recorder must stay
  off and the UI must say so. mediacore's `open_tap` refuses tracks with
  `encryption != None` — verify the refusal surfaces as an event, not a silent
  empty file; egress recording and streaming are already refused in E2EE rooms
  by ADR 0012 decision 4.
- [ ] `src-tauri/src/egress.rs`: leave intact for the LiveKit fallback and the
  eventual mediacore Egress implementation. Do **not** write a one-off
  mediacore backend here (ADR 0010).
- [ ] Rust: `cargo check && cargo test` clean; frontend: `pnpm build` clean.
- [ ] Manual: record a 5-minute desktop meeting; confirm the Ogg plays and the
  S3 key matches the session.

**Gate 1:** recording is honest in the UI (audio vs. local video) and no code
path calls `start_room_egress` against mediacore. Estimated: ~5 days.

---

## Phase 2 — Mobile split (temporary, ~2 weeks standby)

mediacore still ships no resume ("rejoining as a new session"), and TURN is
still not built in (M7 shipped without it). Since `f6ea13c` a relay ships with
the single-host stack, off unless asked for, and `841369f` tells clients where
it is — on top of the coturn deployment path the source review found. Mobile
and corporate networks are exactly where a resume-less rejoin fails, so the
iOS/Android bundles stay on self-hosted LiveKit until mediacore closes resume.

- [ ] No code change: mobile keeps its current `Settings → LiveKit` target.
- [ ] Document the split in the release notes so it is not read as permanent.
- [ ] Watch mediacore's roadmap for TURN (M7) and resume landing.
- [ ] When they land: rerun a mobile spike (WiFi→LTE handoff, 5s network dip)
  against mediacore before any cutover.

**Gate 2:** mediacore resume confirmed in a release, and a relay or coturn path
proven on real devices; mobile spike passes a WiFi→LTE handoff without a full
rejoin. Estimated: standby; re-evaluate at the 6–8 week mark.

---

## Phase 3 — Production ops & load test (1–2 weeks, then cutover)

mediacore's ops scaffolding (Prometheus `/metrics`, `/healthz`, `/readyz`,
SIGTERM drain) is younger than LiveKit's. Prove capacity before pointing
default users at it.

- [ ] Production compose: mediacore + coturn + TLS (Caddy) — extend
  `docker/docker-compose.yml`, do not fork it.
- [ ] Wire Prometheus scrape + alert rules; confirm `/readyz` 503s during
  drain.
- [ ] Load test at VisualTalk scale (our largest expected room). mediacore's
  own `crates/load` bench found one node's ceiling; find ours.
- [ ] Failure test: kill a cluster node mid-meeting; confirm rooms drain and
  survivors reconnect.
- [ ] Flip the default `LIVEKIT_URL` to mediacore for desktop; keep LiveKit as
  a config option for one release.
- [ ] Update `docs/decisions/0010-mediacore-sfu.md` status proposed → accepted.

**Gate 3:** load + failure tests pass at target scale; desktop default is
mediacore; LiveKit remains selectable. Estimated: ~10 days.

---

## What we deliberately are not doing

- Not building a Rust SFU ourselves (evaluated and rejected — see the
  conversation that produced ADR 0010; mediacore is the build).
- Not implementing the `Egress` gRPC service client-side; that is mediacore's
  to add.
- Not dropping LiveKit from mobile until TURN + resume land (Phase 2).
- Not changing `src-tauri/src/e2ee.rs`; it is SFU-agnostic and stays a stub in
  CE.

## Re-evaluation triggers

- MediaCore room-composite MP4 Egress passes P0-8 → revisit Phase 1 and the
  audio-only limit.
- MediaCore's Egress Twirp subset is verified with VisualTalk's client → assess
  whether `egress.rs` works unmodified; do not infer compatibility from API shape.
- mediacore protocol drifts from `livekit-protocol@0.8` → Gate 0 fails; fall
  back to self-hosted LiveKit.
- 6–8 weeks elapsed → re-read mediacore's roadmap and re-run Gate 0 + Gate 2.
- 2026-12-07 desk reassessment (below) → upstream re-pinned `d6cfa79` →
  `aaf0b74` (53 commits); P0-10…P0-14 added; Gate 0 gains P0-10 once media
  E2EE ships.
- ADR 0012 accepted (2026-12-03) → any spike run after that date must pass the
  E2EE rows before Gate 0 signs off.
- mediacore re-licensed to MIT (`9d7bd8c`) → licensing / THIRD_PARTY_NOTICES
  and sovereignty review before any production cutover.

---

## 2026-12-07 desk reassessment (no spike run)

Upstream moved 53 commits since the source review's pin (`d6cfa79..aaf0b74`),
checked against the clone at `/Users/Kateb/_dev/mediacore`:

- **License: MIT** (`9d7bd8c`) — removes the licensing-plan overhang and
  strengthens the sovereignty / open-core story in `Business Plan/`; adds a
  THIRD_PARTY_NOTICES review obligation if we deploy it.
- **Cluster / ops: M8 done** (`1f782e2`, `d6a3b2e`, `577507a`, `e463d99`,
  `1faeb5e`) — Phase 3's weakest leg in November is materially stronger; a
  load bench was added (`7a3b567`).
- **A relay ships, off by default** (`f6ea13c`, `841369f`), on top of the coturn
  deployment path the source review found — Phase 2's TURN half is testable
  now. **Resume is still not implemented** (ROADMAP: do not set RESUME
  anywhere until resume exists), so the mobile split stands.
- **E2EE-aware recording** (ROADMAP, recording section): `open_tap` refuses
  tracks with `encryption != None`, and an `encryption: required` room mode is
  in flight — the honest behaviour ADR 0012 decision 4 needs, but untested
  against our SFrame worker; hence P0-10…P0-12.
- **At the pinned revision, Egress service, video recording, and resume were
  absent.** ADR 0002 streaming (RTMP) and Pro MP4 room-composite recording
  therefore remained LiveKit-only at that pin.

Verdict: ADR 0010 stays **proposed** with the gates amended above — nothing is
reversed, but the spike must prove more than it did in November, against a
newer pin. One owner decision is owed before Phase 1 is scheduled: accept the
recording/streaming split on the mediacore path, track
`mediacore-egress-implementation-plan` upstream, or defer adoption until
Egress lands.

---

## 2026-12-09 desk check — external clone held open Egress WIP (no spike run)

The clone the reassessment used, `/Users/Kateb/_dev/mediacore`, is **not** a
clean pin: it carries uncommitted work on exactly the gap that blocks Phase 1.

```
main @ aaf0b74 (2026-10-21) → origin https://github.com/GlobalArtInc/mediacore
M  crates/server/src/http.rs        M  crates/server/src/peer.rs
M  crates/server/src/lib.rs         M  crates/server/src/state.rs
?? crates/server/src/egress.rs         (516 lines, 16 KB)
?? crates/server/src/egress_service.rs (15 KB)
?? crates/server/src/egress_worker.rs  (29 KB)
?? docs/
```

- Last touched **2026-11-27**; no branch, no commit, no stash, nothing pushed —
  roughly 61 KB of an Egress control-surface vertical slice that a
  `git clean -fd` or a disk failure would erase silently.
- `lib.rs` already declares `pub mod egress; pub mod egress_service;
  pub mod egress_worker;`, so the three untracked modules are load-bearing: the
  tree does not return to upstream state without deleting them.
- **Status unknown: does it compile, and does it pass `cargo test -p
  mediacore-server`?** Nobody has recorded that. Until it is committed and
  built, treat it as unfinished work, not as "Egress exists".

Consequences for scheduling:

1. **The Phase 0 spike cannot sign off today**, independently of this WIP:
   Gate 0 requires P0-10…P0-12 (media E2EE round-trip + simulcast under SFrame
   + recording honesty), and media E2EE is accepted (ADR 0012) but not
   implemented — only the Phase 0 probe exists (`src/lib/e2eeProbe.js`).
2. **The owner decision above is still owed** before Phase 1 is scheduled.
3. The spike's P0-2/P0-3/P0-14 need two physical devices on one LAN — the same
   harness as the still-unverified host-controls two-client test
   (`docs/handover/2026-12-07-*`). Book them as one session, not two.
4. Before any of that: protect and assess the WIP (commit to a branch in the
   clone, push to a fork, run `cargo check`/`cargo test`), otherwise a future
   session re-discovers the same untracked files or loses them.

## 2026-12-10 current-repository note — Egress is implemented, integration unverified

The MediaCore repository containing this roadmap now has a limited Egress
service. It supports the three Twirp methods used by the planned file workflow
(`StartRoomCompositeEgress`, `StopEgress`, and `ListEgress`) and can produce
room-composite MP4 from supported VP8/Opus tracks when a compatible FFmpeg is
provided. The MP4 remains local to the node and job state is in memory; streaming,
durable recovery, and cluster job routing are not included. See
[`egress.md`](egress.md).

This source update does not prove that the separate `/Users/Kateb/_dev/mediacore`
clone's WIP was committed or pushed, nor does it mean the VisualTalk spike has
passed. The P0-8 compatibility test remains open, Gate 0 remains unsigned, and
the 2026-12-09 clone assessment above is retained as a dated snapshot.

---

## Notes / failures

| Item | What happened (exact error, build, SFU version) |
|---|---|
| 2026-12-07 desk reassessment | Doc-level only, no spike run. Gate 0 remains unsigned; every P0 row remains ☐. |
| | |

**Sign-off.** Gate 0 passed: ☐ — desktop on mediacore: ☐ — mobile cutover: ☐