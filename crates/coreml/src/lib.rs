//! A small safe layer over Core ML: load a compiled model, fill tensors and
//! predict. Only what Simbi's speech models need, on top of `objc2-core-ml`.

mod model;
mod tensor;

pub use model::{ComputeUnits, Model, Outputs, PredictedInto};
pub use tensor::{Element, ElementType, Tensor};

use objc2_foundation::NSError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Core ML refused, with its own explanation.
    #[error("{action}: {reason}")]
    CoreMl { action: &'static str, reason: String },
    #[error("the model returned no output named {0:?}")]
    MissingOutput(String),
    #[error("expected {expected:?} elements, found {found:?}")]
    ElementType { expected: ElementType, found: Option<ElementType> },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    fn core_ml(action: &'static str, error: &NSError) -> Self {
        Error::CoreMl { action, reason: error.localizedDescription().to_string() }
    }
}
