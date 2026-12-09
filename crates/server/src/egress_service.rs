use std::path::{Path, PathBuf};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, Method, Uri};
use axum::response::{IntoResponse, Response};
use mediacore_auth::Claims;
use mediacore_proto::mediacore;

use crate::egress::{EgressJob, JobStatus};
use crate::egress_worker::{self, WorkerOptions};
use crate::state::AppState;
use crate::twirp::{self, Codec, Error};

pub const SERVICE_PATH: &str = "/twirp/mediacore.Egress/{method}";
pub const SERVICE: &str = "mediacore.Egress";
pub const PATH_PREFIX: &str = "/twirp/mediacore.Egress/";
pub const ALIAS_PATH: &str = "/twirp/livekit.Egress/{method}";
pub const ALIAS_PREFIX: &str = "/twirp/livekit.Egress/";
pub const ALIAS_SERVICE: &str = "livekit.Egress";

const QUEUE_CAPACITY: usize = 128;

pub async fn handler(
    State(state): State<AppState>,
    AxumPath(method): AxumPath<String>,
    verb: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let service = if uri.path().starts_with(ALIAS_PREFIX) {
        ALIAS_SERVICE
    } else {
        SERVICE
    };

    match serve(&state, service, &method, &verb, &headers, &body) {
        Ok(response) => response,
        Err(error) => {
            tracing::info!(
                %service,
                %method,
                code = error.code.as_str(),
                message = %error.message,
                "Egress service call refused"
            );
            error.into_response()
        }
    }
}

fn serve(
    state: &AppState,
    service: &str,
    method: &str,
    verb: &Method,
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<Response, Error> {
    if verb != Method::POST {
        return Err(Error::bad_route(format!(
            "unsupported method {verb}, every Twirp call is a POST"
        )));
    }

    let codec = Codec::from_headers(headers)?;
    let claims = mediacore_auth::verify(twirp::bearer(headers)?, &state.config.keys)
        .map_err(|error| Error::unauthenticated(error.to_string()))?;

    match method {
        "StartRoomCompositeEgress" => {
            let request: mediacore::RoomCompositeEgressRequest = twirp::decode(codec, body)?;
            let info = start_room_composite(state, &claims, request)?;
            twirp::encode(codec, &info)
        }
        "StopEgress" => {
            let request: mediacore::StopEgressRequest = twirp::decode(codec, body)?;
            let info = stop(state, &claims, request)?;
            twirp::encode(codec, &info)
        }
        "ListEgress" => {
            let request: mediacore::ListEgressRequest = twirp::decode(codec, body)?;
            let response = list(state, &claims, request)?;
            twirp::encode(codec, &response)
        }
        "StartEgress"
        | "UpdateLayout"
        | "UpdateStream"
        | "StartWebEgress"
        | "StartParticipantEgress"
        | "StartTrackCompositeEgress"
        | "StartTrackEgress" => Err(Error::unimplemented(format!(
            "{method} is not supported; MediaCore Egress currently supports room-composite MP4 file recording"
        ))),
        unknown => Err(Error::bad_route(format!(
            "{service} has no method `{unknown}`"
        ))),
    }
}

fn start_room_composite(
    state: &AppState,
    claims: &Claims,
    request: mediacore::RoomCompositeEgressRequest,
) -> Result<mediacore::EgressInfo, Error> {
    authorize_room(claims, &request.room_name)?;
    if state.registry.room(&request.room_name).is_none() {
        return Err(Error::not_found(format!(
            "room `{}` is not active on this MediaCore node",
            request.room_name
        )));
    }
    let output = validate_request(&request)?;
    let output_path = state.config.recording.directory.join("egress").join(output);
    let (id, receiver, capture_stats) = state
        .egress
        .start_job(
            &request.room_name,
            QUEUE_CAPACITY,
            Some(output_path.clone()),
            Some(request.clone()),
        )
        .map_err(|error| {
            if error.to_string().contains("already active") {
                Error::new(twirp::Code::AlreadyExists, error.to_string())
            } else {
                Error::internal(format!("starting Egress capture: {error:#}"))
            }
        })?;

    let started_at = std::time::Instant::now();
    let worker_options = WorkerOptions {
        output: output_path,
        started_at,
        audio_only: request.audio_only,
        video_only: request.video_only,
    };
    if let Err(error) = egress_worker::start(
        receiver,
        capture_stats,
        worker_options,
        std::sync::Arc::downgrade(&state.egress),
        id.clone(),
    ) {
        let _ = state.egress.stop_capture(&id);
        let _ = state.egress.mark_failed(&id, format!("{error:#}"));
        return Err(Error::internal(format!(
            "starting Egress media worker: {error:#}"
        )));
    }

    let job = state
        .egress
        .job(&id)
        .map_err(|error| Error::internal(format!("reading Egress job: {error:#}")))?;
    Ok(to_info(&job))
}

#[allow(deprecated)]
fn validate_request(request: &mediacore::RoomCompositeEgressRequest) -> Result<String, Error> {
    if request.room_name.trim().is_empty() {
        return Err(Error::invalid_argument("room_name is required"));
    }
    if request.audio_only && request.video_only {
        return Err(Error::invalid_argument(
            "audio_only and video_only cannot both be true",
        ));
    }
    if !request.layout.is_empty() && request.layout != "grid" {
        return Err(Error::unimplemented(
            "only the `grid` room-composite layout is supported",
        ));
    }
    if !request.custom_base_url.is_empty() {
        return Err(Error::unimplemented(
            "custom_base_url is not supported by room-composite Egress",
        ));
    }
    if request.audio_mixing != mediacore::AudioMixing::DefaultMixing as i32 {
        return Err(Error::unimplemented(
            "only the default audio mixing mode is supported",
        ));
    }
    if !request.stream_outputs.is_empty()
        || !request.segment_outputs.is_empty()
        || !request.image_outputs.is_empty()
        || !request.webhooks.is_empty()
    {
        return Err(Error::unimplemented(
            "Egress supports one MP4 file output and does not support streams, segments, images, or webhooks",
        ));
    }
    if request.options.is_some_and(|options| {
        !matches!(
            options,
            mediacore::room_composite_egress_request::Options::Preset(0)
        )
    }) {
        return Err(Error::unimplemented(
            "custom Egress encoding options are not supported; the output is H.264/AAC at 720p30",
        ));
    }

    let mut outputs = request.file_outputs.iter().collect::<Vec<_>>();
    match &request.output {
        Some(mediacore::room_composite_egress_request::Output::File(file)) => {
            outputs.push(file);
        }
        Some(_) => {
            return Err(Error::unimplemented(
                "room-composite Egress supports only a file output",
            ));
        }
        None => {}
    }
    if outputs.len() != 1 {
        return Err(Error::invalid_argument(
            "exactly one MP4 file output is required",
        ));
    }
    let file = outputs[0];
    if file.output.is_some() {
        return Err(Error::unimplemented(
            "remote storage outputs are not supported; provide a local filepath",
        ));
    }
    let file_type = mediacore::EncodedFileType::try_from(file.file_type)
        .map_err(|_| Error::invalid_argument("file_type is invalid"))?;
    if !matches!(
        file_type,
        mediacore::EncodedFileType::DefaultFiletype | mediacore::EncodedFileType::Mp4
    ) {
        return Err(Error::unimplemented(
            "only MP4 file output is supported by room-composite Egress",
        ));
    }

    let filename = Path::new(&file.filepath)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| Error::invalid_argument("file output filepath must include a filename"))?;
    if !filename.to_ascii_lowercase().ends_with(".mp4") {
        return Err(Error::invalid_argument(
            "room-composite Egress output filename must end in .mp4",
        ));
    }
    Ok(filename.to_owned())
}

fn stop(
    state: &AppState,
    claims: &Claims,
    request: mediacore::StopEgressRequest,
) -> Result<mediacore::EgressInfo, Error> {
    ensure_room_record(claims)?;
    let job = state.egress.job(&request.egress_id).map_err(|_| {
        Error::not_found(format!("Egress job `{}` was not found", request.egress_id))
    })?;
    if job.room != claims.video.room {
        return Err(Error::not_found(format!(
            "Egress job `{}` was not found",
            request.egress_id
        )));
    }
    if matches!(job.status, JobStatus::Starting | JobStatus::Active) {
        state
            .egress
            .stop_capture(&request.egress_id)
            .map_err(|error| Error::internal(format!("stopping Egress capture: {error:#}")))?;
    }
    let job = state
        .egress
        .job(&request.egress_id)
        .map_err(|error| Error::internal(format!("reading Egress job: {error:#}")))?;
    Ok(to_info(&job))
}

fn list(
    state: &AppState,
    claims: &Claims,
    request: mediacore::ListEgressRequest,
) -> Result<mediacore::ListEgressResponse, Error> {
    ensure_room_record(claims)?;
    let room = if request.room_name.is_empty() {
        claims.video.room.as_str()
    } else {
        if request.room_name != claims.video.room {
            return Err(Error::permission_denied(format!(
                "this token may record room `{}`, not `{}`",
                claims.video.room, request.room_name
            )));
        }
        request.room_name.as_str()
    };

    let items = state
        .egress
        .list_jobs(Some(room), request.active)
        .map_err(|error| Error::internal(format!("listing Egress jobs: {error:#}")))?
        .into_iter()
        .filter(|job| request.egress_id.is_empty() || job.id == request.egress_id)
        .map(|job| to_info(&job))
        .collect();
    Ok(mediacore::ListEgressResponse {
        items,
        next_page_token: None,
    })
}

fn authorize_room(claims: &Claims, room: &str) -> Result<(), Error> {
    ensure_room_record(claims)?;
    if room.trim().is_empty() {
        return Err(Error::invalid_argument("room_name is required"));
    }
    if claims.video.room != room {
        return Err(Error::permission_denied(format!(
            "this token may record room `{}`, not `{room}`",
            claims.video.room
        )));
    }
    Ok(())
}

fn ensure_room_record(claims: &Claims) -> Result<(), Error> {
    if !claims.video.room_record.unwrap_or(false) {
        return Err(Error::permission_denied(
            "this token does not carry the roomRecord grant",
        ));
    }
    if claims.video.room.trim().is_empty() {
        return Err(Error::permission_denied(
            "the roomRecord grant must be scoped to a room",
        ));
    }
    Ok(())
}

fn to_info(job: &EgressJob) -> mediacore::EgressInfo {
    let request = job
        .request
        .clone()
        .map(mediacore::egress_info::Request::RoomComposite);
    let file_results = if job.status == JobStatus::Complete {
        job.output
            .as_ref()
            .map(|path| vec![file_info(path, job)])
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    mediacore::EgressInfo {
        egress_id: job.id.clone(),
        room_id: String::new(),
        room_name: job.room.clone(),
        source_type: mediacore::EgressSourceType::Sdk as i32,
        status: status_code(job.status) as i32,
        started_at: job.started_at_ms,
        ended_at: job.ended_at_ms,
        updated_at: if job.ended_at_ms == 0 {
            job.started_at_ms
        } else {
            job.ended_at_ms
        },
        stream_results: Vec::new(),
        file_results,
        segment_results: Vec::new(),
        image_results: Vec::new(),
        error: job.error.clone().unwrap_or_default(),
        error_code: if job.status == JobStatus::Failed {
            1
        } else {
            0
        },
        details: String::new(),
        manifest_location: String::new(),
        backup_storage_used: false,
        retry_count: 0,
        request,
        result: None,
    }
}

fn status_code(status: JobStatus) -> mediacore::EgressStatus {
    match status {
        JobStatus::Starting => mediacore::EgressStatus::EgressStarting,
        JobStatus::Active => mediacore::EgressStatus::EgressActive,
        JobStatus::Ending => mediacore::EgressStatus::EgressEnding,
        JobStatus::Complete => mediacore::EgressStatus::EgressComplete,
        JobStatus::Failed => mediacore::EgressStatus::EgressFailed,
    }
}

fn file_info(path: &PathBuf, job: &EgressJob) -> mediacore::FileInfo {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    mediacore::FileInfo {
        filename,
        started_at: job.started_at_ms,
        ended_at: job.ended_at_ms,
        duration: job.ended_at_ms.saturating_sub(job.started_at_ms),
        size: job.size.min(i64::MAX as u64) as i64,
        location: path.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mediacore_auth::VideoGrant;

    fn request(filepath: &str) -> mediacore::RoomCompositeEgressRequest {
        mediacore::RoomCompositeEgressRequest {
            room_name: "room-a".to_owned(),
            file_outputs: vec![mediacore::EncodedFileOutput {
                file_type: mediacore::EncodedFileType::Mp4 as i32,
                filepath: filepath.to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn validates_mp4_output_and_limits_it_to_a_filename() {
        assert_eq!(
            validate_request(&request("../../meeting.mp4")).unwrap(),
            "meeting.mp4"
        );
    }

    #[test]
    fn rejects_non_mp4_and_multiple_outputs() {
        assert!(validate_request(&request("meeting.ogg")).is_err());

        let mut multiple = request("meeting.mp4");
        multiple.file_outputs.push(multiple.file_outputs[0].clone());
        assert!(validate_request(&multiple).is_err());
    }

    #[test]
    fn egress_authorization_is_room_scoped_and_requires_record_grant() {
        let claims = Claims {
            video: VideoGrant {
                room: "room-a".to_owned(),
                room_record: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(authorize_room(&claims, "room-a").is_ok());
        assert!(authorize_room(&claims, "room-b").is_err());

        let without_grant = Claims {
            video: VideoGrant {
                room: "room-a".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(authorize_room(&without_grant, "room-a").is_err());
    }
}
