//! The host's avatar: read, upload and remove. Files are small; reads and writes run
//! on the blocking pool.

use axum::http::StatusCode;

use super::super::{ApiError, ApiResult, Proto, err};
use crate::api::protobuf::Readmitted;
use crate::host_avatar::{Avatar, HostAvatar};
use crate::shared::wire;

fn reply(avatar: Option<Avatar>) -> wire::HostAvatar {
    avatar.map_or_else(wire::HostAvatar::default, |avatar| wire::HostAvatar {
        mime: avatar.mime.to_owned(),
        data: avatar.data,
        uploaded: avatar.uploaded,
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce(HostAvatar) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(move || work(HostAvatar::from_env()))
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

pub(crate) async fn get_host_avatar() -> ApiResult<wire::HostAvatar> {
    blocking(|avatar| Ok(Proto(reply(avatar.read())))).await
}

pub(crate) async fn put_host_avatar(
    Readmitted(upload): Readmitted<wire::HostAvatarUpload>,
) -> ApiResult<wire::HostAvatar> {
    blocking(move |avatar| {
        avatar
            .save(&upload.data)
            .map_err(|error| err(StatusCode::BAD_REQUEST, error))?;
        Ok(Proto(reply(avatar.read())))
    })
    .await
}

pub(crate) async fn delete_host_avatar() -> ApiResult<wire::HostAvatar> {
    blocking(|avatar| {
        avatar
            .remove()
            .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?;
        Ok(Proto(reply(avatar.read())))
    })
    .await
}
