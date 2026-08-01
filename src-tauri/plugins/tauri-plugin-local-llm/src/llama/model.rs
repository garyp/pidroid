use llama_cpp_2::model::LlamaModel;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use super::{backend, Error};

pub struct ModelLoadParams {
    pub model_path: String,
    pub n_gpu_layers: Option<u32>,
    pub use_mmap: Option<bool>,
    pub use_mlock: Option<bool>,
}

pub struct Model {
    model: LlamaModel,
}

/// `Arc` and not a bare `Model` on purpose: `LlamaCppEngine::generate` must
/// return before the decode finishes (see `LocalLlmEngine::generate`'s
/// contract), so it clones this handle into a blocking task rather than
/// borrowing from the engine.
pub type ModelRef = Arc<Model>;

/// GGUF files start with the four ASCII bytes "GGUF". Checked before handing
/// the path to llama.cpp so a catalog entry that declares the wrong runtime
/// fails with a clear message instead of an opaque loader error.
pub(crate) fn has_gguf_magic(header: &[u8]) -> bool {
    header.starts_with(b"GGUF")
}

impl Model {
    pub fn load(params: ModelLoadParams) -> Result<ModelRef, Error> {
        let path = Path::new(&params.model_path);
        if !path.exists() {
            return Err(Error::NotFound {
                what: "Model file",
                path: params.model_path.clone(),
            });
        }

        let mut header = [0u8; 4];
        let read = std::fs::File::open(path)
            .and_then(|mut f| f.read(&mut header))
            .map_err(|e| Error::Llama {
                op: "Failed to read model header",
                message: e.to_string(),
            })?;
        if !has_gguf_magic(&header[..read]) {
            return Err(Error::InvalidInput(format!(
                "{} is not a GGUF file (bad magic) — check the catalog entry's runtime",
                params.model_path
            )));
        }

        let backend = backend()?;
        let mut model_params = llama_cpp_2::model::params::LlamaModelParams::default();
        if let Some(n) = params.n_gpu_layers {
            model_params = model_params.with_n_gpu_layers(n);
        }
        if let Some(m) = params.use_mmap {
            model_params = model_params.with_use_mmap(m);
        }
        if let Some(l) = params.use_mlock {
            model_params = model_params.with_use_mlock(l);
        }

        let model = LlamaModel::load_from_file(backend, path, &model_params).map_err(|e| {
            Error::Llama { op: "Failed to load model", message: e.to_string() }
        })?;
        Ok(Arc::new(Model { model }))
    }

    pub(crate) fn model(&self) -> &LlamaModel {
        &self.model
    }
}

#[cfg(test)]
mod tests {
    use super::has_gguf_magic;

    #[test]
    fn accepts_a_gguf_header() {
        assert!(has_gguf_magic(b"GGUF\x03\x00\x00\x00"));
    }

    #[test]
    fn rejects_a_non_gguf_header() {
        assert!(!has_gguf_magic(b"\x00asm\x01\x00\x00\x00"));
        assert!(!has_gguf_magic(b"GGU"));
        assert!(!has_gguf_magic(b""));
    }
}
