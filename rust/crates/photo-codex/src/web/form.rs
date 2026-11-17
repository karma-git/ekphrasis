//! FastAPI-compatible text forms, accepting browser FormData and URL encoding.
use axum::extract::{Form, FromRequest, Multipart, Request};
use pc_core::Error;
use serde::de::DeserializeOwned;

use super::routes::WebError;

pub struct TextForm<T>(pub T);

impl<S, T> FromRequest<S> for TextForm<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = WebError;
    async fn from_request(
        request: Request,
        state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        let multipart = request
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("multipart/form-data"));
        if !multipart {
            let Form(value) = Form::<T>::from_request(request, state)
                .await
                .map_err(|e| Error::BadInput(e.to_string()))?;
            return Ok(Self(value));
        }
        let mut multipart = Multipart::from_request(request, state)
            .await
            .map_err(|e| Error::BadInput(e.to_string()))?;
        let mut values = Vec::new();
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| Error::BadInput(e.to_string()))?
        {
            let name = field.name().unwrap_or("").to_owned();
            let value = field
                .text()
                .await
                .map_err(|e| Error::BadInput(e.to_string()))?;
            values.push((name, value));
        }
        let encoded =
            serde_urlencoded::to_string(values).map_err(|e| Error::BadInput(e.to_string()))?;
        serde_urlencoded::from_str(&encoded)
            .map(Self)
            .map_err(|e| WebError(Error::BadInput(e.to_string())))
    }
}
