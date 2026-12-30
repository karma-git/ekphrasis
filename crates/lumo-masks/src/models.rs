//! The four models, their files and download URLs (same as `masks.MODELS`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub key: &'static str,
    pub file: &'static str,
    pub url: &'static str,
}

pub const MODELS: [Model; 4] = [
    Model {
        key: "detector",
        file: "yolox_m.onnx",
        url:
            "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_m.onnx",
    },
    Model {
        key: "people",
        file: "u2net_human_seg.onnx",
        url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2net_human_seg.onnx",
    },
    Model {
        key: "subject",
        file: "isnet-general-use.onnx",
        url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx",
    },
    Model {
        key: "lama",
        file: "lama_fp32.onnx",
        url: "https://huggingface.co/Carve/LaMa-ONNX/resolve/main/lama_fp32.onnx",
    },
];

pub fn model(key: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.key == key)
}
