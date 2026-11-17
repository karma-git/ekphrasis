//! CPU inference and atomic, per-model downloads.
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fs2::FileExt;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use pc_core::store::Root;
use pc_core::{Error, Result};

use crate::models::{model, MODELS};

pub type Log<'a> = Option<&'a dyn Fn(&str)>;
#[derive(Debug, Clone)]
pub struct TensorData {
    pub shape: Vec<i64>,
    pub values: Vec<f32>,
}

/// Only the ONNX boundary is replaced in tests; preprocessing stays real.
pub trait Segmenter: Send + Sync {
    fn infer(&self, key: &str, inputs: &[TensorData], log: Log<'_>) -> Result<TensorData>;
    fn warm(&self) -> Result<()> {
        Ok(())
    }
}

pub fn ensure_model(root: &Root, key: &str, log: Log<'_>) -> Result<PathBuf> {
    let model = model(key).ok_or_else(|| Error::BadInput(format!("unknown model {key}")))?;
    let path = root.models().join(model.file);
    if path.is_file() {
        return Ok(path);
    }
    if root.offline {
        return Err(Error::BadInput(
            "network is disabled: model is not available locally".into(),
        ));
    }
    std::fs::create_dir_all(root.models())?;
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("download.lock"))?;
    lock.lock_exclusive()?;
    // Another process may have completed the same download while we waited.
    if path.is_file() {
        FileExt::unlock(&lock)?;
        return Ok(path);
    }
    let part = path.with_extension("part");
    let result = (|| {
        if let Some(log) = log {
            log(&format!("Скачиваю модель {} (один раз)…", model.file));
        }
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(900)))
            .timeout_connect(Some(Duration::from_secs(60)))
            .build();
        let agent = ureq::Agent::new_with_config(config);
        let mut response = agent
            .get(model.url)
            .call()
            .map_err(|e| Error::Image(format!("model download: {e}")))?;
        let total = response.body().content_length();
        let mut reader = response.body_mut().as_reader();
        let mut output = std::fs::File::create(&part)?;
        let (mut done, mut mark) = (0u64, 10u64);
        let mut buffer = vec![0; 1 << 20];
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            output.write_all(&buffer[..n])?;
            done += n as u64;
            if let Some(total) = total.filter(|n| *n > 0) {
                let percent = done * 100 / total;
                if percent >= mark {
                    if let Some(log) = log {
                        log(&format!(
                            "  {}: {percent}% из {} МБ",
                            model.file,
                            total >> 20
                        ));
                    }
                    mark += 10;
                }
            }
        }
        if done == 0 || total.is_some_and(|n| n != done) {
            return Err(Error::Image("incomplete model download".into()));
        }
        output.sync_all()?;
        drop(output);
        std::fs::rename(&part, &path)?;
        Ok(path.clone())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(part);
    }
    FileExt::unlock(&lock)?;
    result
}

pub struct OrtSegmenter {
    root: Root,
    environment: Mutex<Option<Arc<Environment>>>,
    sessions: [Mutex<Option<Session>>; 4],
}

impl OrtSegmenter {
    pub fn new(root: Root) -> Self {
        Self {
            root,
            environment: Mutex::new(None),
            sessions: std::array::from_fn(|_| Mutex::new(None)),
        }
    }
    fn with_session<T>(
        &self,
        key: &str,
        log: Log<'_>,
        f: impl FnOnce(&mut Session) -> Result<T>,
    ) -> Result<T> {
        let index = MODELS
            .iter()
            .position(|m| m.key == key)
            .ok_or_else(|| Error::BadInput(format!("unknown model {key}")))?;
        let mut session = self.sessions[index]
            .lock()
            .map_err(|_| Error::Image("model session lock poisoned".into()))?;
        if session.is_none() {
            let path = ensure_model(&self.root, key, log)?;
            let environment = {
                let mut env = self
                    .environment
                    .lock()
                    .map_err(|_| Error::Image("ONNX environment lock poisoned".into()))?;
                if env.is_none() {
                    *env = Some(Arc::new(
                        ort::init()
                            .with_name("Photo Codex")
                            .build()
                            .map_err(onnx_error)?,
                    ));
                }
                Arc::clone(env.as_ref().unwrap())
            };
            *session = Some(
                Session::builder(&environment)
                    .map_err(onnx_error)?
                    .with_intra_threads(2)
                    .map_err(onnx_error)?
                    .commit_from_file(path)
                    .map_err(onnx_error)?,
            );
        }
        f(session.as_mut().unwrap())
    }
}

fn onnx_error(e: impl std::fmt::Display) -> Error {
    Error::Image(format!("ONNX: {e}"))
}

impl Segmenter for OrtSegmenter {
    fn infer(&self, key: &str, inputs: &[TensorData], log: Log<'_>) -> Result<TensorData> {
        self.with_session(key, log, |session| {
            if session.inputs().len() != inputs.len() {
                return Err(Error::BadInput("incorrect model input count".into()));
            }
            let values: Vec<_> = inputs
                .iter()
                .zip(session.inputs())
                .map(|(input, outlet)| {
                    Tensor::from_array((
                        input.shape.clone(),
                        input.values.clone().into_boxed_slice(),
                    ))
                    .map(|t| (outlet.name().to_owned(), t))
                    .map_err(onnx_error)
                })
                .collect::<Result<_>>()?;
            let output = session.run(values).map_err(onnx_error)?;
            let (shape, values) = output[0].try_extract_tensor::<f32>().map_err(onnx_error)?;
            Ok(TensorData {
                shape: shape.to_vec(),
                values: values.to_vec(),
            })
        })
    }
    fn warm(&self) -> Result<()> {
        for key in ["detector", "people", "lama"] {
            if self.root.models().join(model(key).unwrap().file).is_file() {
                self.with_session(key, None, |_| Ok(()))?;
            }
        }
        Ok(())
    }
}
