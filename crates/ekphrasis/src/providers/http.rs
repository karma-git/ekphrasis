//! Wire formats are isolated here. Credentials only go to their own endpoint.
use super::{ImageProvider, Provider, VisionProvider};
use base64::prelude::*;
use ek_core::{Error, Result};
use reqwest::{multipart, redirect::Policy, Client, RequestBuilder, Url};
use serde_json::{json, Value};
use std::time::Duration;

pub(super) struct Api {
    provider: Provider,
    model: String,
    endpoint: Url,
    key: Option<String>,
}

fn setting(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::Provider(format!("Set {name} for this provider")))
}

fn compatible_url(base: &str) -> Result<Url> {
    let invalid = || {
        Error::Provider(
            "Expected an HTTPS or loopback API base URL without credentials, query or fragment"
                .into(),
        )
    };
    let url = Url::parse(&format!("{}/chat/completions", base.trim_end_matches('/')))
        .map_err(|_| invalid())?;
    if !(url.scheme() == "https"
        || url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
    {
        return Err(invalid());
    }
    Ok(url)
}

impl Api {
    pub(super) fn new(
        provider: Provider,
        image: bool,
        model_override: Option<&str>,
    ) -> Result<Self> {
        match provider {
            Provider::Off => return Err(Error::Provider("AI provider explicitly disabled".into())),
            Provider::Unknown => return Err(Error::Provider("Unknown AI provider".into())),
            Provider::Antigravity => return Err(Error::Provider("Antigravity supports MCP discovery. Its execution backend is disabled pending image and permission verification.".into())),
            _ => {}
        }
        if image && !matches!(provider, Provider::Openai | Provider::Gemini) {
            return Err(Error::Provider(format!(
                "{provider} cannot generate images"
            )));
        }
        let model = match model_override {
            Some(m) => m.to_owned(),
            None => setting(if image {
                "EKPHRASIS_IMAGE_MODEL"
            } else {
                "EKPHRASIS_VISION_MODEL"
            })?,
        };
        if model.trim().is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
            return Err(Error::Provider("Invalid model name".into()));
        }
        let (endpoint, key) = match provider {
            Provider::Openai => {
                let url = if image {
                    "https://api.openai.com/v1/images/edits"
                } else {
                    "https://api.openai.com/v1/chat/completions"
                };
                (Url::parse(url).unwrap(), Some(setting("OPENAI_API_KEY")?))
            }
            Provider::Anthropic => (
                Url::parse("https://api.anthropic.com/v1/messages").unwrap(),
                Some(setting("ANTHROPIC_API_KEY")?),
            ),
            Provider::Gemini => {
                if !model
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                {
                    return Err(Error::Provider(
                        "Expected a Gemini model ID without a path".into(),
                    ));
                }
                (Url::parse(&format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent")).unwrap(),
                Some(setting("GEMINI_API_KEY")?))
            }
            Provider::OpenaiCompatible => (
                compatible_url(&setting("EKPHRASIS_OPENAI_BASE_URL")?)?,
                setting("EKPHRASIS_COMPATIBLE_API_KEY").ok(),
            ),
            Provider::Ollama => (compatible_url("http://127.0.0.1:11434/v1")?, None),
            Provider::LmStudio => (compatible_url("http://127.0.0.1:1234/v1")?, None),
            _ => return Err(Error::Provider("Expected an HTTP provider".into())),
        };
        Ok(Self {
            provider,
            model,
            endpoint,
            key,
        })
    }

    pub(super) fn route(&self) -> String {
        json!([self.provider, self.endpoint.as_str(), self.model]).to_string()
    }

    fn post(&self) -> Result<RequestBuilder> {
        let mut builder = Client::builder();
        if matches!(
            self.endpoint.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]")
        ) {
            // Loopback photos must never go through an outbound proxy.
            builder = builder.no_proxy();
        }
        let client = builder
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(180))
            .build()
            .map_err(|_| Error::Provider("HTTP client unavailable".into()))?;
        let req = client.post(self.endpoint.clone());
        let Some(key) = &self.key else { return Ok(req) };
        Ok(match self.provider {
            Provider::Gemini => req.header("x-goog-api-key", key),
            Provider::Anthropic => req
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01"),
            _ => req.bearer_auth(key),
        })
    }

    fn content(&self, prompt: String, images: Vec<Vec<u8>>, image: bool) -> Value {
        let mut parts = images.into_iter().map(|pixels| {
            let data = BASE64_STANDARD.encode(pixels);
            match self.provider {
                Provider::Gemini => json!({"inlineData":{"mimeType":"image/png","data":data}}),
                Provider::Anthropic => json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":data}}),
                _ => json!({"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}),
            }
        }).collect::<Vec<_>>();
        if self.provider == Provider::Gemini {
            parts.push(json!({"text":prompt}));
            let mut body = json!({"contents":[{"role":"user","parts":parts}]});
            if image {
                body["generationConfig"] = json!({"responseModalities":["TEXT","IMAGE"]});
            }
            return body;
        }
        parts.push(json!({"type":"text","text":prompt}));
        let mut body = json!({"model":self.model,"messages":[{"role":"user","content":parts}]});
        if self.provider == Provider::Anthropic {
            body["max_tokens"] = 4096.into();
        }
        body
    }

    fn text(&self, data: &Value) -> Result<String> {
        let incomplete = match self.provider {
            Provider::Anthropic => data["stop_reason"]
                .as_str()
                .is_some_and(|s| s != "end_turn"),
            Provider::Gemini => data["candidates"][0]["finishReason"]
                .as_str()
                .is_some_and(|s| s != "STOP"),
            _ => data["choices"][0]["finish_reason"]
                .as_str()
                .is_some_and(|s| s != "stop"),
        };
        if incomplete {
            return Err(Error::Provider(
                "Provider returned incomplete output".into(),
            ));
        }
        let text = match self.provider {
            Provider::Anthropic => data["content"]
                .as_array()
                .and_then(|a| a.iter().find_map(|p| p["text"].as_str())),
            Provider::Gemini => data["candidates"][0]["content"]["parts"]
                .as_array()
                .and_then(|a| a.iter().find_map(|p| p["text"].as_str())),
            _ => data["choices"][0]["message"]["content"].as_str(),
        };
        text.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| Error::Provider("No text returned by provider".into()))
    }
}

async fn send(request: RequestBuilder, limit: usize) -> Result<Value> {
    // Server errors may include prompt text, data URLs, credentials or private endpoints.
    let mut response = request.send().await.map_err(|e| {
        Error::Provider(if e.is_timeout() {
            "AI request timed out".into()
        } else {
            "AI request failed. Check the endpoint, model, and credentials.".into()
        })
    })?;
    if !response.status().is_success() {
        return Err(Error::Provider(format!(
            "AI service returned HTTP {}",
            response.status().as_u16()
        )));
    }
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Error::Provider("Interrupted AI response".into()))?
    {
        if data.len() + chunk.len() > limit {
            return Err(Error::Provider("AI response too large".into()));
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| Error::Provider("Invalid AI service response".into()))
}

impl VisionProvider for Api {
    async fn complete(&self, prompt: String, images: Vec<Vec<u8>>) -> Result<String> {
        let request = self.post()?.json(&self.content(prompt, images, false));
        self.text(&send(request, 1024 * 1024).await?)
    }
}

impl ImageProvider for Api {
    async fn edit(&self, instruction: String, images: Vec<Vec<u8>>) -> Result<Vec<u8>> {
        let req = self.post()?;
        let request = match self.provider {
            Provider::Openai => {
                let mut form = multipart::Form::new()
                    .text("model", self.model.clone())
                    .text("prompt", instruction);
                let name = if images.len() > 1 { "image[]" } else { "image" };
                for (i, data) in images.into_iter().enumerate() {
                    let part = multipart::Part::bytes(data)
                        .file_name(format!("input{i}.png"))
                        .mime_str("image/png")
                        .unwrap();
                    form = form.part(name, part);
                }
                req.multipart(form)
            }
            Provider::Gemini => req.json(&self.content(instruction, images, true)),
            _ => return Err(Error::Provider("Image generation unavailable".into())),
        };
        let data = send(request, 32 * 1024 * 1024).await?;
        let content = match self.provider {
            Provider::Openai => data["data"][0]["b64_json"].as_str(),
            _ => data["candidates"][0]["content"]["parts"]
                .as_array()
                .and_then(|parts| parts.iter().find_map(|p| p["inlineData"]["data"].as_str())),
        };
        content
            .and_then(|s| BASE64_STANDARD.decode(s).ok())
            .ok_or_else(|| Error::Provider("Provider returned no inline image".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    fn api(provider: Provider) -> Api {
        Api {
            provider,
            model: "test".into(),
            endpoint: Url::parse("https://example.invalid").unwrap(),
            key: Some("example".into()),
        }
    }

    #[test]
    fn restricts_urls_and_separates_provider_credentials() {
        for base in [
            "file:///tmp/x",
            "http://example.org",
            "https://user:pass@example.org",
            "https://example.org?q=x",
            "https://example.org#fragment",
        ] {
            assert!(compatible_url(base).is_err());
        }
        assert_eq!(
            compatible_url("http://[::1]:1000/v1").unwrap().path(),
            "/v1/chat/completions"
        );
        for (provider, header, expected) in [
            (Provider::Gemini, "x-goog-api-key", "example"),
            (Provider::Anthropic, "x-api-key", "example"),
            (Provider::Openai, "authorization", "Bearer example"),
        ] {
            let mut api = api(provider);
            let req = api.post().unwrap().build().unwrap();
            assert_eq!(req.headers()[header], expected);
            assert_eq!(req.url(), &api.endpoint);
            let route = api.route();
            api.key = Some("rotated".into());
            assert_eq!(route, api.route());
            api.model = "other".into();
            assert_ne!(route, api.route());
            api.model = "test".into();
            api.endpoint.set_path("/new");
            assert_ne!(route, api.route());
        }
    }

    #[test]
    fn structured_formats_round_trip_and_reject_partial_answers() {
        let google = api(Provider::Gemini);
        let body = google.content("grade".into(), vec![vec![1]], false);
        assert_eq!(
            body["contents"][0]["parts"][0]["inlineData"]["data"],
            "AQ=="
        );
        let text = google.text(&json!({"candidates":[{"content":{"parts":[{"text":"ok"}]}}]}));
        assert_eq!(text.unwrap(), "ok");
        let claude = api(Provider::Anthropic);
        let body = claude.content("grade".into(), vec![vec![1]], false);
        assert_eq!(body["messages"][0]["content"][0]["source"]["data"], "AQ==");
        assert_eq!(
            claude.text(&json!({"content":[{"text":"ok"}]})).unwrap(),
            "ok"
        );
        assert!(claude
            .text(&json!({"content":[{"text":"partial"}],"stop_reason":"max_tokens"}))
            .is_err());
        assert!(api(Provider::Openai)
            .text(&json!({"choices":[{"finish_reason":"length","message":{"content":"partial"}}]}))
            .is_err());
    }

    #[tokio::test]
    async fn image_adapters_send_multiple_inputs_and_require_inline_pixels() {
        for (provider, response) in [
            (
                Provider::Gemini,
                json!({"candidates":[{"content":{"parts":[{"text":"ok"},{"inlineData":{"data":"AQI="}}]}}]}),
            ),
            (Provider::Openai, json!({"data":[{"b64_json":"AQI="}]})),
        ] {
            let mut api = api(provider);
            let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
            api.endpoint = Url::parse(&format!("http://{}", server.local_addr().unwrap())).unwrap();
            let mock = tokio::spawn(async move {
                let (stream, _) = server.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    assert!(stream.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        len = size.trim().parse().unwrap();
                    }
                }
                let mut data = vec![0; len];
                stream.read_exact(&mut data).await.unwrap();
                let body = response.to_string();
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.get_mut().write_all(header.as_bytes()).await.unwrap();
                data
            });
            let bytes = api
                .edit("restore".into(), vec![vec![1], vec![2]])
                .await
                .unwrap();
            assert_eq!(bytes, [1, 2]);
            let sent = mock.await.unwrap();
            if provider == Provider::Gemini {
                let body: Value = serde_json::from_slice(&sent).unwrap();
                assert_eq!(body["generationConfig"]["responseModalities"][1], "IMAGE");
                assert_eq!(
                    body["contents"][0]["parts"][1]["inlineData"]["data"],
                    "Ag=="
                );
            } else {
                let multipart = String::from_utf8_lossy(&sent);
                assert!(multipart.contains("input0.png") && multipart.contains("input1.png"));
                assert!(multipart.contains("restore"));
            }
        }
    }
}
