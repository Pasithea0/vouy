use glide_core::{DesktopNode, RectI32};

#[derive(Clone, Debug)]
pub struct OcrRegion {
    pub bounds: RectI32,
    pub png_or_rgb: Vec<u8>,
}

/// Hook for local CPU ONNX `ocrs` sparse-app OCR (~20 ms on dirty regions only).
pub trait OcrEngine: Send + Sync {
    fn recognize(&self, region: &OcrRegion) -> Vec<DesktopNode>;
}

/// Default no-op adapter active until local `ocrs` ONNX weights are installed.
#[derive(Default)]
pub struct SparseOcrAdapter;

impl OcrEngine for SparseOcrAdapter {
    fn recognize(&self, _region: &OcrRegion) -> Vec<DesktopNode> {
        Vec::new()
    }
}
