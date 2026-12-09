use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Weak;
use std::sync::atomic::Ordering;
use std::time::Instant;

use anyhow::{Context as _, anyhow, bail};
use mediacore_recording::ogg::OggWriter;
use mediacore_recording::opus;
use mediacore_transport::str0m::format::Codec;
use mediacore_transport::str0m::media::MediaData;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::egress::{CaptureStats, CapturedFrame, EgressManager};

const CANVAS_WIDTH: u32 = 1280;
const CANVAS_HEIGHT: u32 = 720;
const MAX_VIDEO_TRACKS: usize = 16;
const IVF_CLOCK_RATE: u64 = 90_000;
const AUDIO_CLOCK_RATE: u64 = 48_000;

#[derive(Debug, Clone)]
pub struct WorkerOptions {
    pub output: PathBuf,
    pub started_at: Instant,
    pub audio_only: bool,
    pub video_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerResult {
    pub output: PathBuf,
    pub size: u64,
}

pub fn start(
    receiver: mpsc::Receiver<CapturedFrame>,
    capture_stats: CaptureStats,
    options: WorkerOptions,
    manager: Weak<EgressManager>,
    id: String,
) -> anyhow::Result<oneshot::Receiver<anyhow::Result<WorkerResult>>> {
    let (done_tx, done_rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("mediacore-egress-worker".to_owned())
        .spawn(move || {
            let result = probe_ffmpeg(&options).and_then(|()| {
                let activation = manager.upgrade().map(|manager| manager.mark_active(&id));
                match activation {
                    Some(Ok(())) | None => run(receiver, &capture_stats, &options),
                    Some(Err(error)) => Err(error.context("marking Egress job active")),
                }
            });
            let manager = manager.upgrade();
            let result = match result {
                Ok(result) => match manager.as_ref() {
                    Some(manager) => {
                        match manager.mark_complete(&id, result.output.clone(), result.size) {
                            Ok(()) => Ok(result),
                            Err(error) => mark_failed(Some(manager), &id, error),
                        }
                    }
                    None => Ok(result),
                },
                Err(error) => mark_failed(manager.as_deref(), &id, error),
            };
            let _ = done_tx.send(result);
        })
        .context("starting the Egress worker thread")?;
    Ok(done_rx)
}

fn mark_failed(
    manager: Option<&EgressManager>,
    id: &str,
    error: anyhow::Error,
) -> anyhow::Result<WorkerResult> {
    let Some(manager) = manager else {
        return Err(error);
    };
    match manager.mark_failed(id, format!("{error:#}")) {
        Ok(()) => Err(error),
        Err(state_error) => Err(error.context(format!(
            "also failed to update Egress job state: {state_error:#}"
        ))),
    }
}

fn run(
    mut receiver: mpsc::Receiver<CapturedFrame>,
    capture_stats: &CaptureStats,
    options: &WorkerOptions,
) -> anyhow::Result<WorkerResult> {
    let output_parent = options
        .output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(output_parent).with_context(|| {
        format!(
            "creating Egress output directory {}",
            output_parent.display()
        )
    })?;
    let work_dir = output_parent.join(format!(".mediacore-egress-{}", Uuid::new_v4()));
    fs::create_dir(&work_dir)
        .with_context(|| format!("creating Egress work directory {}", work_dir.display()))?;

    let result = collect_and_render(&mut receiver, capture_stats, options, &work_dir);
    let cleanup = fs::remove_dir_all(&work_dir)
        .with_context(|| format!("removing Egress work directory {}", work_dir.display()));
    match (result, cleanup) {
        (Ok(result), Ok(())) => Ok(result),
        (Ok(result), Err(error)) => {
            tracing::warn!(%error, "Egress output finalized but temporary files could not be removed");
            Ok(result)
        }
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(cleanup_error)) => Err(error.context(format!(
            "also failed to remove Egress work directory: {cleanup_error:#}"
        ))),
    }
}

fn collect_and_render(
    receiver: &mut mpsc::Receiver<CapturedFrame>,
    capture_stats: &CaptureStats,
    options: &WorkerOptions,
    work_dir: &Path,
) -> anyhow::Result<WorkerResult> {
    let mut tracks = HashMap::<String, TrackWriter>::new();
    while let Some(frame) = receiver.blocking_recv() {
        capture_stats
            .queued_bytes
            .fetch_sub(frame.media.data.len() as u64, Ordering::Relaxed);
        if options.audio_only && frame.media.params.spec().codec.is_video() {
            continue;
        }
        if options.video_only && frame.media.params.spec().codec.is_audio() {
            continue;
        }

        if !tracks.contains_key(&frame.track_sid)
            && frame.media.params.spec().codec.is_video()
            && tracks
                .values()
                .filter(|track| matches!(track, TrackWriter::Video(_)))
                .count()
                >= MAX_VIDEO_TRACKS
        {
            bail!(
                "Egress received more than {MAX_VIDEO_TRACKS} video tracks; the grid limit was exceeded"
            );
        }

        let track = tracks
            .entry(frame.track_sid.clone())
            .or_insert_with(|| TrackWriter::new(&frame, options.started_at, work_dir));
        track.push(frame.media)?;
    }
    let dropped = capture_stats.dropped_frames.load(Ordering::Relaxed);
    if dropped > 0 {
        bail!(
            "Egress lost {} media frames to backpressure; refusing to publish an incomplete MP4",
            dropped
        );
    }

    let mut videos = Vec::new();
    let mut audios = Vec::new();
    for (track_id, track) in tracks {
        match track.finish()? {
            Some(TrackFile::Video(path)) => videos.push((track_id, path)),
            Some(TrackFile::Audio(path)) => audios.push((track_id, path)),
            None => {}
        }
    }

    if videos.is_empty() && audios.is_empty() {
        bail!("Egress stopped without receiving any supported audio or video frames");
    }
    if !options.audio_only && videos.is_empty() {
        bail!("Egress received no decodable VP8 video track");
    }
    if !options.video_only && audios.is_empty() {
        bail!("Egress received no valid Opus audio track");
    }

    let staged_output = work_dir.join("final.mp4");
    let staged_options = WorkerOptions {
        output: staged_output.clone(),
        ..options.clone()
    };
    render(&videos, &audios, &staged_options)?;
    let size = fs::metadata(&staged_output)
        .with_context(|| format!("reading staged Egress file {}", staged_output.display()))?
        .len();
    if size == 0 {
        bail!("Egress worker produced an empty output file");
    }
    fs::hard_link(&staged_output, &options.output).with_context(|| {
        format!(
            "publishing Egress output without replacing an existing file: {}",
            options.output.display()
        )
    })?;

    Ok(WorkerResult {
        output: options.output.clone(),
        size,
    })
}

enum TrackWriter {
    Video(Vp8Writer),
    Audio(OpusWriter),
    Unsupported(String),
}

impl TrackWriter {
    fn new(frame: &CapturedFrame, started_at: Instant, work_dir: &Path) -> Self {
        let codec = frame.media.params.spec().codec;
        let path = work_dir.join(format!("{}.{}", Uuid::new_v4(), extension(codec)));
        let offset = frame
            .media
            .network_time
            .saturating_duration_since(started_at)
            .as_micros() as u64;
        let first_time = frame.media.time.as_micros();

        match codec {
            Codec::Vp8 => TrackWriter::Video(Vp8Writer::new(path, first_time, offset)),
            Codec::Opus => TrackWriter::Audio(OpusWriter::new(path, first_time, offset)),
            _ => TrackWriter::Unsupported(format!(
                "Egress does not support codec `{codec}` on track `{}`",
                frame.track_sid
            )),
        }
    }

    fn push(&mut self, media: Box<MediaData>) -> anyhow::Result<()> {
        match self {
            Self::Video(writer) => writer.push(&media),
            Self::Audio(writer) => writer.push(&media),
            Self::Unsupported(message) => bail!("{message}"),
        }
    }

    fn finish(self) -> anyhow::Result<Option<TrackFile>> {
        match self {
            Self::Video(writer) => writer.finish().map(|path| path.map(TrackFile::Video)),
            Self::Audio(writer) => writer.finish().map(|path| path.map(TrackFile::Audio)),
            Self::Unsupported(message) => bail!("{message}"),
        }
    }
}

fn extension(codec: Codec) -> &'static str {
    match codec {
        Codec::Vp8 => "ivf",
        Codec::Opus => "ogg",
        _ => "unsupported",
    }
}

enum TrackFile {
    Video(PathBuf),
    Audio(PathBuf),
}

struct Vp8Writer {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    first_time_us: u64,
    network_offset_us: u64,
    frames: u32,
    last_pts: Option<u64>,
}

impl Vp8Writer {
    fn new(path: PathBuf, first_time_us: u64, network_offset_us: u64) -> Self {
        Self {
            path,
            file: None,
            first_time_us,
            network_offset_us,
            frames: 0,
            last_pts: None,
        }
    }

    fn push(&mut self, media: &MediaData) -> anyhow::Result<()> {
        if self.file.is_none() {
            if !media.is_keyframe() {
                return Ok(());
            }
            let Some(dimensions) = vp8_dimensions(&media.data) else {
                bail!("received a VP8 keyframe with an invalid frame header");
            };
            let file = File::create(&self.path)
                .with_context(|| format!("creating VP8 spool {}", self.path.display()))?;
            let mut writer = BufWriter::new(file);
            write_ivf_header(&mut writer, dimensions)?;
            self.file = Some(writer);
        }

        let timestamp_us = self
            .network_offset_us
            .saturating_add(media.time.as_micros().saturating_sub(self.first_time_us));
        let mut pts = timestamp_us.saturating_mul(IVF_CLOCK_RATE) / 1_000_000;
        if let Some(last_pts) = self.last_pts {
            pts = pts.max(last_pts.saturating_add(1));
        }

        let data_len = u32::try_from(media.data.len()).context("VP8 frame exceeds IVF limit")?;
        let writer = self.file.as_mut().expect("VP8 writer opened above");
        writer.write_all(&data_len.to_le_bytes())?;
        writer.write_all(&pts.to_le_bytes())?;
        writer.write_all(&media.data)?;
        self.frames = self.frames.saturating_add(1);
        self.last_pts = Some(pts);
        Ok(())
    }

    fn finish(mut self) -> anyhow::Result<Option<PathBuf>> {
        let Some(mut writer) = self.file.take() else {
            return Ok(None);
        };
        writer.flush()?;
        let mut file = writer
            .into_inner()
            .map_err(|error| error.into_error())
            .context("flushing VP8 spool")?;
        file.seek(SeekFrom::Start(24))?;
        file.write_all(&self.frames.to_le_bytes())?;
        file.flush()?;
        Ok(Some(self.path))
    }
}

fn write_ivf_header(writer: &mut impl Write, dimensions: (u16, u16)) -> std::io::Result<()> {
    writer.write_all(b"DKIF")?;
    writer.write_all(&0u16.to_le_bytes())?;
    writer.write_all(&32u16.to_le_bytes())?;
    writer.write_all(b"VP80")?;
    writer.write_all(&dimensions.0.to_le_bytes())?;
    writer.write_all(&dimensions.1.to_le_bytes())?;
    writer.write_all(&(IVF_CLOCK_RATE as u32).to_le_bytes())?;
    writer.write_all(&1u32.to_le_bytes())?;
    writer.write_all(&0u32.to_le_bytes())?;
    writer.write_all(&0u32.to_le_bytes())
}

fn vp8_dimensions(frame: &[u8]) -> Option<(u16, u16)> {
    if frame.len() < 10 || frame[0] & 1 != 0 || frame[3..6] != [0x9d, 0x01, 0x2a] {
        return None;
    }
    let width = u16::from_le_bytes([frame[6], frame[7]]) & 0x3fff;
    let height = u16::from_le_bytes([frame[8], frame[9]]) & 0x3fff;
    (width > 0 && height > 0).then_some((width, height))
}

struct OpusWriter {
    path: PathBuf,
    writer: Option<OggWriter<BufWriter<File>>>,
    first_time_us: u64,
    network_offset_us: u64,
    granule: u64,
    stereo: Option<bool>,
}

impl OpusWriter {
    fn new(path: PathBuf, first_time_us: u64, network_offset_us: u64) -> Self {
        Self {
            path,
            writer: None,
            first_time_us,
            network_offset_us,
            granule: 0,
            stereo: None,
        }
    }

    fn push(&mut self, media: &MediaData) -> anyhow::Result<()> {
        let Some(toc) = opus::read(&media.data) else {
            bail!("received an invalid Opus packet");
        };
        if self.writer.is_none() {
            let file = File::create(&self.path)
                .with_context(|| format!("creating Opus spool {}", self.path.display()))?;
            let serial = u32::from_le_bytes(Uuid::new_v4().as_bytes()[..4].try_into()?);
            self.writer = Some(
                OggWriter::new(
                    BufWriter::new(file),
                    serial,
                    if toc.stereo { 2 } else { 1 },
                    48_000,
                )
                .context("creating Opus/Ogg stream")?,
            );
            self.stereo = Some(toc.stereo);
        }

        let timestamp_us = self
            .network_offset_us
            .saturating_add(media.time.as_micros().saturating_sub(self.first_time_us));
        let packet_start = timestamp_us.saturating_mul(AUDIO_CLOCK_RATE) / 1_000_000;
        while packet_start.saturating_sub(self.granule) >= opus::SILENCE_SAMPLES {
            self.granule = self.granule.saturating_add(opus::SILENCE_SAMPLES);
            let silence = opus::silence(self.stereo.unwrap_or(toc.stereo));
            self.writer
                .as_mut()
                .expect("Opus writer opened above")
                .packet(&silence, self.granule, false)
                .context("writing silence into Opus/Ogg stream")?;
        }

        let packet_end = packet_start.saturating_add(u64::from(toc.samples));
        if packet_start < self.granule || packet_end <= self.granule {
            return Ok(());
        }
        let discontinuous = packet_start > self.granule;
        self.granule = packet_end;
        self.writer
            .as_mut()
            .expect("Opus writer opened above")
            .packet(&media.data, self.granule, discontinuous)
            .context("writing Opus packet")?;
        Ok(())
    }

    fn finish(mut self) -> anyhow::Result<Option<PathBuf>> {
        let Some(mut writer) = self.writer.take() else {
            return Ok(None);
        };
        writer.flush(true).context("finalizing Opus/Ogg stream")?;
        let file = writer
            .into_inner()
            .into_inner()
            .map_err(|error| error.into_error())
            .context("flushing Opus/Ogg spool")?;
        file.sync_all().context("syncing Opus/Ogg spool")?;
        Ok(Some(self.path))
    }
}

fn render(
    videos: &[(String, PathBuf)],
    audios: &[(String, PathBuf)],
    options: &WorkerOptions,
) -> anyhow::Result<()> {
    let mut command = Command::new(ffmpeg_program());
    command.arg("-hide_banner").arg("-loglevel").arg("error");
    let mut input = 0usize;
    let mut video_inputs = Vec::new();
    let mut audio_inputs = Vec::new();

    for (_, path) in videos {
        command.arg("-i").arg(path);
        video_inputs.push(input);
        input += 1;
    }
    for (_, path) in audios {
        command.arg("-i").arg(path);
        audio_inputs.push(input);
        input += 1;
    }

    let mut filters = Vec::new();
    if !videos.is_empty() {
        let columns = if videos.len() == 1 {
            1
        } else if videos.len() <= 4 {
            2
        } else {
            4
        };
        let tile_width = CANVAS_WIDTH / columns as u32;
        let tile_height = CANVAS_HEIGHT / columns as u32;
        let mut tiles = Vec::new();
        let mut layout = Vec::new();
        for (position, input) in video_inputs.iter().enumerate() {
            let tile = format!("v{position}");
            filters.push(format!(
                "[{input}:v]scale={tile_width}:{tile_height}:force_original_aspect_ratio=decrease,\
                 pad={tile_width}:{tile_height}:(ow-iw)/2:(oh-ih)/2,setsar=1[{tile}]"
            ));
            tiles.push(format!("[{tile}]"));
            layout.push(format!(
                "{}_{}",
                position % columns * tile_width as usize,
                position / columns * tile_height as usize
            ));
        }
        filters.push(format!(
            "{}xstack=inputs={}:layout={}:fill=black, pad={CANVAS_WIDTH}:{CANVAS_HEIGHT}:0:0:color=black, fps=30[vout]",
            tiles.join(""),
            videos.len(),
            layout.join("|")
        ));
    }
    if !audios.is_empty() {
        let inputs = audio_inputs
            .iter()
            .map(|index| format!("[{index}:a]"))
            .collect::<String>();
        filters.push(format!(
            "{inputs}amix=inputs={}:duration=longest:dropout_transition=0[aout]",
            audios.len()
        ));
    }

    if !filters.is_empty() {
        command.arg("-filter_complex").arg(filters.join(";"));
    }
    if !videos.is_empty() {
        command.arg("-map").arg("[vout]");
    }
    if !audios.is_empty() {
        command.arg("-map").arg("[aout]");
    }
    if !videos.is_empty() {
        command
            .arg("-c:v")
            .arg("libx264")
            .arg("-preset")
            .arg("veryfast");
    } else {
        command.arg("-vn");
    }
    if !audios.is_empty() {
        command.arg("-c:a").arg("aac");
    } else {
        command.arg("-an");
    }
    command
        .arg("-movflags")
        .arg("+faststart")
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-r")
        .arg("30")
        .arg("-shortest")
        .arg("-n")
        .arg(&options.output);

    let result = command
        .output()
        .with_context(|| "starting FFmpeg for Egress finalization")?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        return Err(anyhow!(
            "FFmpeg Egress finalization failed ({}): {}",
            result.status,
            stderr.trim()
        ));
    }
    Ok(())
}

fn probe_ffmpeg(options: &WorkerOptions) -> anyhow::Result<()> {
    let program = ffmpeg_program();
    let version = Command::new(&program)
        .arg("-version")
        .output()
        .with_context(|| format!("starting FFmpeg executable {}", program.to_string_lossy()))?;
    if !version.status.success() {
        bail!(
            "FFmpeg executable {} returned {} for -version",
            program.to_string_lossy(),
            version.status
        );
    }

    let encoders = ffmpeg_listing(&program, "-encoders")?;
    let decoders = ffmpeg_listing(&program, "-decoders")?;
    let demuxers = ffmpeg_listing(&program, "-demuxers")?;
    let muxers = ffmpeg_listing(&program, "-muxers")?;
    let filters = ffmpeg_listing(&program, "-filters")?;
    if !options.audio_only && !has_named_tool(&encoders, "libx264") {
        bail!("FFmpeg is missing the required libx264 encoder");
    }
    if !options.video_only && !has_named_tool(&encoders, "aac") {
        bail!("FFmpeg is missing the required AAC encoder");
    }
    if !options.audio_only && !has_named_tool(&decoders, "vp8") {
        bail!("FFmpeg is missing the required VP8 decoder");
    }
    if !options.video_only && !has_named_tool(&decoders, "opus") {
        bail!("FFmpeg is missing the required Opus decoder");
    }
    if !options.audio_only && !has_named_tool(&demuxers, "ivf") {
        bail!("FFmpeg is missing the required IVF demuxer");
    }
    if !options.video_only && !has_named_tool(&demuxers, "ogg") {
        bail!("FFmpeg is missing the required Ogg demuxer");
    }
    if !has_named_tool(&muxers, "mp4") {
        bail!("FFmpeg is missing the required MP4 muxer");
    }
    for filter in [
        (!options.audio_only).then_some("xstack"),
        (!options.audio_only).then_some("scale"),
        (!options.audio_only).then_some("pad"),
        (!options.audio_only).then_some("fps"),
        (!options.video_only).then_some("amix"),
    ]
    .into_iter()
    .flatten()
    {
        if !has_named_tool(&filters, filter) {
            bail!("FFmpeg is missing the required `{filter}` filter");
        }
    }
    Ok(())
}

fn ffmpeg_listing(program: &std::ffi::OsStr, option: &str) -> anyhow::Result<String> {
    let result = Command::new(program)
        .arg("-hide_banner")
        .arg(option)
        .output()
        .with_context(|| format!("listing FFmpeg capabilities with {option}"))?;
    if !result.status.success() {
        bail!("FFmpeg returned {} while listing {option}", result.status);
    }
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    ))
}

fn has_named_tool(listing: &str, name: &str) -> bool {
    listing
        .lines()
        .any(|line| line.split_whitespace().any(|column| column == name))
}

fn ffmpeg_program() -> std::ffi::OsString {
    std::env::var_os("MEDIACORE_FFMPEG").unwrap_or_else(|| "ffmpeg".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;
    use std::time::Duration;

    use mediacore_transport::str0m::format::{
        CodecExtra, CodecSpec, FormatParams, PayloadParams, Vp8CodecExtra,
    };
    use mediacore_transport::str0m::media::{ExtensionValues, Frequency, MediaTime, Mid, Pt};
    use mediacore_transport::str0m::rtp::SeqNo;

    #[test]
    #[ignore = "requires FFmpeg with libvpx, libx264, AAC, Opus decoding, and ffprobe"]
    fn composes_tracks_into_playable_720p_mp4() {
        let directory = tempfile::tempdir().unwrap();
        let video = directory.path().join("input.ivf");
        let output = directory.path().join("composite.mp4");

        run_ffmpeg(
            [
                "-f",
                "lavfi",
                "-i",
                "color=c=red:size=160x90:rate=15",
                "-t",
                "1",
                "-an",
                "-c:v",
                "libvpx",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-f",
                "ivf",
            ],
            &video,
        );
        let video_frames = read_ivf_frames(&fs::read(video).unwrap());

        let started_at = Instant::now();
        let options = WorkerOptions {
            output: output.clone(),
            started_at,
            audio_only: false,
            video_only: false,
        };
        probe_ffmpeg(&options).unwrap();
        let (sender, mut receiver) = mpsc::channel(256);
        let dropped_frames = Arc::new(AtomicU64::new(0));
        let queued_bytes = Arc::new(AtomicU64::new(0));
        for track in ["video-1", "video-2"] {
            for (index, (_, frame)) in video_frames.iter().enumerate() {
                let media = synthetic_media(
                    Codec::Vp8,
                    frame.clone(),
                    index as u64 * 6_000,
                    index as u64,
                    started_at,
                    index == 0,
                );
                queued_bytes.fetch_add(media.data.len() as u64, Ordering::Relaxed);
                sender
                    .try_send(CapturedFrame {
                        participant_sid: format!("participant-{track}"),
                        track_sid: track.to_owned(),
                        mid: track.to_owned(),
                        media: Box::new(media),
                    })
                    .unwrap();
            }
        }
        for track in ["audio-1", "audio-2"] {
            for index in 0..50 {
                let media = synthetic_media(
                    Codec::Opus,
                    opus::silence(true).to_vec(),
                    index * opus::SILENCE_SAMPLES,
                    index,
                    started_at,
                    false,
                );
                queued_bytes.fetch_add(media.data.len() as u64, Ordering::Relaxed);
                sender
                    .try_send(CapturedFrame {
                        participant_sid: format!("participant-{track}"),
                        track_sid: track.to_owned(),
                        mid: track.to_owned(),
                        media: Box::new(media),
                    })
                    .unwrap();
            }
        }
        drop(sender);
        let stats = CaptureStats {
            dropped_frames,
            queued_bytes: Arc::clone(&queued_bytes),
        };
        let work_dir = directory.path().join("work");
        fs::create_dir(&work_dir).unwrap();
        collect_and_render(&mut receiver, &stats, &options, &work_dir).unwrap();
        assert_eq!(queued_bytes.load(Ordering::Relaxed), 0);

        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,width,height,r_frame_rate",
                "-of",
                "json",
            ])
            .arg(output)
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "ffprobe failed: {}",
            String::from_utf8_lossy(&probe.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
        let streams = result["streams"].as_array().unwrap();
        let video = streams
            .iter()
            .find(|stream| stream["codec_name"] == "h264")
            .unwrap();
        assert_eq!(video["width"], CANVAS_WIDTH);
        assert_eq!(video["height"], CANVAS_HEIGHT);
        assert_eq!(video["r_frame_rate"], "30/1");
        assert!(streams.iter().any(|stream| stream["codec_name"] == "aac"));
    }

    fn synthetic_media(
        codec: Codec,
        data: Vec<u8>,
        timestamp: u64,
        sequence: u64,
        started_at: Instant,
        keyframe: bool,
    ) -> MediaData {
        let clock_rate = if codec == Codec::Vp8 {
            Frequency::NINETY_KHZ
        } else {
            Frequency::FORTY_EIGHT_KHZ
        };
        let spec = CodecSpec {
            codec,
            clock_rate,
            channels: (codec == Codec::Opus).then_some(2),
            format: FormatParams::default(),
        };
        let payload = PayloadParams::new(Pt::from(96_u8), None, spec);
        let offset_micros = timestamp * 1_000_000 / u64::from(clock_rate.get());
        MediaData {
            mid: Mid::from(if codec == Codec::Vp8 { "v0" } else { "a0" }),
            pt: Pt::from(96_u8),
            rid: None,
            params: payload,
            time: MediaTime::new(timestamp, clock_rate),
            network_time: started_at + Duration::from_micros(offset_micros),
            seq_range: SeqNo::from(sequence)..=SeqNo::from(sequence),
            contiguous: true,
            data: data.into(),
            ext_vals: ExtensionValues::default(),
            codec_extra: if codec == Codec::Vp8 {
                CodecExtra::Vp8(Vp8CodecExtra {
                    discardable: false,
                    sync: false,
                    layer_index: 0,
                    picture_id: Some(sequence),
                    tl0_picture_id: Some(sequence),
                    is_keyframe: keyframe,
                })
            } else {
                CodecExtra::None
            },
            last_sender_info: None,
            audio_start_of_talk_spurt: false,
        }
    }

    fn read_ivf_frames(input: &[u8]) -> Vec<(u64, Vec<u8>)> {
        assert_eq!(&input[..4], b"DKIF");
        let mut frames = Vec::new();
        let mut offset = 32;
        while offset + 12 <= input.len() {
            let size = u32::from_le_bytes(input[offset..offset + 4].try_into().unwrap()) as usize;
            let timestamp = u64::from_le_bytes(input[offset + 4..offset + 12].try_into().unwrap());
            offset += 12;
            frames.push((timestamp, input[offset..offset + size].to_vec()));
            offset += size;
        }
        assert!(!frames.is_empty());
        frames
    }

    fn run_ffmpeg<const N: usize>(args: [&str; N], output: &Path) {
        let result = Command::new(ffmpeg_program())
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .args(args)
            .arg(output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "FFmpeg input generation failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
