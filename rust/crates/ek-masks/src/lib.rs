//! Local ONNX models: people, subject and LaMa inpainting (port of `masks.py`, design §4).

pub mod editing;
pub mod models;
pub mod morphology;
pub mod operations;
mod prompts;
pub mod runtime;
pub mod segment;
