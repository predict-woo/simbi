use std::path::Path;

use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel, MLModelConfiguration,
    MLPredictionOptions,
};
use objc2_foundation::{NSDictionary, NSString, NSURL};

use crate::{Error, Result, Tensor};

/// Which processors Core ML may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputeUnits {
    CpuOnly,
    CpuAndNeuralEngine,
}

/// A loaded Core ML model (one function of it, for a multifunction model).
pub struct Model(Retained<MLModel>);

// SAFETY: Core ML documents `MLModel` predictions as safe to call from any
// thread, and nothing else here touches the model after loading.
unsafe impl Send for Model {}
// SAFETY: as above.
unsafe impl Sync for Model {}

impl Model {
    /// Loads a compiled model (`.mlmodelc`). Blocks: the first load on a machine
    /// compiles it for the chosen processors, which can take a minute.
    ///
    /// `function` picks one function of a multifunction model (macOS 15 and later).
    pub fn load(path: &Path, units: ComputeUnits, function: Option<&str>) -> Result<Self> {
        autoreleasepool(|_| {
            // SAFETY: configuring a fresh object with values of the documented types.
            let configuration = unsafe {
                let configuration = MLModelConfiguration::new();
                configuration.setComputeUnits(match units {
                    ComputeUnits::CpuOnly => MLComputeUnits::CPUOnly,
                    ComputeUnits::CpuAndNeuralEngine => MLComputeUnits::CPUAndNeuralEngine,
                });
                if let Some(function) = function {
                    configuration.setFunctionName(Some(&NSString::from_str(function)));
                }
                configuration
            };
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            // SAFETY: a file URL and a valid configuration.
            unsafe { MLModel::modelWithContentsOfURL_configuration_error(&url, &configuration) }
                .map(Self)
                .map_err(|error| Error::core_ml("loading the model", &error))
        })
    }

    pub fn predict(&self, inputs: &[(&str, &Tensor)]) -> Result<Outputs> {
        self.run(inputs, None)
    }

    /// Like [`Model::predict`], offering `backing` as the storage of the output
    /// `name` to save an allocation. Core ML may decline and return its own array,
    /// so this hands back whichever tensor really holds the output.
    pub fn predict_into<'a>(
        &self,
        inputs: &[(&str, &Tensor)],
        name: &str,
        backing: &'a mut Tensor,
    ) -> Result<PredictedInto<'a>> {
        let output = self.run(inputs, Some((name, backing)))?.tensor(name)?;
        let backing_used = Retained::as_ptr(output.array()) == Retained::as_ptr(backing.array());
        Ok(if backing_used { PredictedInto::Backing(backing) } else { PredictedInto::Returned(output) })
    }

    fn run(&self, inputs: &[(&str, &Tensor)], backing: Option<(&str, &Tensor)>) -> Result<Outputs> {
        autoreleasepool(|_| {
            let names = inputs.iter().map(|(name, _)| NSString::from_str(name)).collect::<Vec<_>>();
            let values = inputs
                .iter()
                // SAFETY: a valid multi-array.
                .map(|(_, tensor)| unsafe { MLFeatureValue::featureValueWithMultiArray(tensor.array()) })
                .map(|value| Retained::into_super(Retained::into_super(value)))
                .collect::<Vec<Retained<AnyObject>>>();
            let names = names.iter().map(|name| &**name).collect::<Vec<_>>();
            let dictionary = NSDictionary::from_retained_objects(&names, &values);
            // SAFETY: every value is an `MLFeatureValue`, as the initializer requires.
            let provider = unsafe {
                MLDictionaryFeatureProvider::initWithDictionary_error(MLDictionaryFeatureProvider::alloc(), &dictionary)
            }
            .map_err(|error| Error::core_ml("preparing the inputs", &error))?;

            // SAFETY: a fresh options object; the backing is a multi-array, a documented type.
            let options = unsafe { MLPredictionOptions::new() };
            if let Some((name, tensor)) = backing {
                let array: Retained<AnyObject> = Retained::into_super(Retained::into_super(tensor.array().clone()));
                // SAFETY: as above.
                unsafe {
                    options.setOutputBackings(&NSDictionary::from_retained_objects(
                        &[&*NSString::from_str(name)],
                        &[array],
                    ));
                }
            }
            // SAFETY: valid inputs and options; prediction is thread-safe.
            unsafe { self.0.predictionFromFeatures_options_error(ProtocolObject::from_ref(&*provider), &options) }
                .map(Outputs)
                .map_err(|error| Error::core_ml("running the model", &error))
        })
    }
}

/// Where [`Model::predict_into`] left the output.
pub enum PredictedInto<'a> {
    Backing(&'a Tensor),
    Returned(Tensor),
}

impl std::ops::Deref for PredictedInto<'_> {
    type Target = Tensor;

    fn deref(&self) -> &Tensor {
        match self {
            Self::Backing(tensor) => tensor,
            Self::Returned(tensor) => tensor,
        }
    }
}

/// The named results of one prediction.
pub struct Outputs(Retained<ProtocolObject<dyn MLFeatureProvider>>);

impl Outputs {
    pub fn tensor(&self, name: &str) -> Result<Tensor> {
        // SAFETY: looking a feature up by name; a missing one is `None`.
        unsafe { self.0.featureValueForName(&NSString::from_str(name)).and_then(|value| value.multiArrayValue()) }
            .map(Tensor::wrap)
            .ok_or_else(|| Error::MissingOutput(name.to_owned()))
    }
}
