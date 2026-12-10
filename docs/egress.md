# Room-composite Egress

MediaCore exposes the Twirp `mediacore.Egress` service at
`/twirp/mediacore.Egress/`. The `livekit.Egress` path is also registered as a
compatibility alias for VisualTalk clients.

## Supported workflow

- `StartRoomCompositeEgress` starts one room-scoped capture and returns its
  Egress ID.
- `StopEgress` closes that capture and finalizes the MP4 asynchronously.
- `ListEgress` returns jobs for the caller's authorized room.
- Requests require a token with the `roomRecord` grant scoped to the same room.
- Output is stored under `<recording.directory>/egress/`; the request's
  `filepath` is reduced to its filename so it cannot select an arbitrary
  filesystem path.
- The default grid output is H.264/AAC MP4 at 1280x720 and 30 fps. VP8 video and
  Opus audio are currently supported. The grid accepts at most 16 video tracks.
- One capture may run per room. The publisher path never waits for the Egress
  worker; its queue is capped at 128 frames and 32 MiB. If frames are dropped,
  the job fails rather than publishing an incomplete recording. Queue and byte
  budget drops are included in the job result. A frame dropped while the capture
  registry is temporarily write-locked is counted internally but is not
  currently attributed to a job.
- At most four jobs may be starting, capturing, or finalizing across a MediaCore
  process. The in-memory registry retains at most 1,000 jobs, evicting the
  oldest terminal job when it needs space.

The existing automatic per-participant Opus/Ogg recorder is independent and
remains unchanged.

## Runtime dependency

The media worker probes FFmpeg before marking a job active, then invokes it to
compose and encode the MP4 after capture stops. It resolves the executable from
`MEDIACORE_FFMPEG`, or from `PATH` when that variable is unset. It checks that
the executable runs correctly and has the required `libx264`/AAC encoders, VP8
video and Opus audio decoders, MP4 muxer, IVF/Ogg demuxers, and audio/video
filters. If FFmpeg is unavailable or missing a capability, the job is reported
as failed with the reason; MediaCore does not silently report a successful
recording.

The repository's Docker images do not bundle FFmpeg. A deployment that enables
Egress must provide a compatible FFmpeg executable and its runtime libraries in
the server container, and set `MEDIACORE_FFMPEG` if it is not on `PATH`. The
required executable must support VP8/IVF and Opus/Ogg decoding, `libx264`,
AAC, `xstack`, and `amix`. Review the selected FFmpeg build's license and
corresponding-source obligations before redistributing it with a MediaCore
image.

Egress files are currently local to the MediaCore node. They are not uploaded to
object storage, and the in-memory job registry is not recovered after a server
restart. Deployments must account for local disk capacity and node affinity
until durable job storage and upload support are added.
