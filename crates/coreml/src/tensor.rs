use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::slice;

use block2::StackBlock;
use half::f16;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_ml::{MLMultiArray, MLMultiArrayDataType};
use objc2_foundation::{NSArray, NSInteger, NSNumber};

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementType {
    Float16,
    Float32,
}

impl ElementType {
    fn from_core_ml(kind: MLMultiArrayDataType) -> Option<Self> {
        match kind {
            MLMultiArrayDataType::Float16 => Some(Self::Float16),
            MLMultiArrayDataType::Float32 => Some(Self::Float32),
            _ => None,
        }
    }

    fn to_core_ml(self) -> MLMultiArrayDataType {
        match self {
            Self::Float16 => MLMultiArrayDataType::Float16,
            Self::Float32 => MLMultiArrayDataType::Float32,
        }
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for half::f16 {}
    impl Sealed for f32 {}
}

/// A number type tensors can hold. Every bit pattern is a valid value.
pub trait Element: Copy + sealed::Sealed {
    const TYPE: ElementType;
}

impl Element for f16 {
    const TYPE: ElementType = ElementType::Float16;
}

impl Element for f32 {
    const TYPE: ElementType = ElementType::Float32;
}

/// A Core ML multi-array. Core ML may lay rows out with padding, so index
/// elements through [`Tensor::strides`] unless [`Tensor::is_dense`].
pub struct Tensor {
    array: Retained<MLMultiArray>,
    shape: Vec<usize>,
    strides: Vec<usize>,
}

// SAFETY: a multi-array is a plain buffer with no thread affinity. Writing takes
// `&mut self`, so no two threads can touch the contents while one is writing.
unsafe impl Send for Tensor {}
// SAFETY: as above.
unsafe impl Sync for Tensor {}

impl Tensor {
    pub fn zeros<T: Element>(shape: &[usize]) -> Result<Self> {
        let sizes = shape.iter().map(|&n| NSNumber::new_usize(n)).collect::<Vec<_>>();
        // SAFETY: the shape holds NSNumbers, as the initializer requires.
        let array = unsafe {
            MLMultiArray::initWithShape_dataType_error(
                MLMultiArray::alloc(),
                &NSArray::from_retained_slice(&sizes),
                T::TYPE.to_core_ml(),
            )
        }
        .map_err(|error| Error::core_ml("allocating a tensor", &error))?;
        let mut tensor = Self::wrap(array);
        tensor.with_bytes_mut(|bytes| bytes.fill(0));
        Ok(tensor)
    }

    pub(crate) fn wrap(array: Retained<MLMultiArray>) -> Self {
        // SAFETY: plain property reads.
        let (shape, strides) = unsafe { (array.shape(), array.strides()) };
        let sizes = |numbers: &NSArray<NSNumber>| numbers.iter().map(|n| n.as_usize()).collect();
        Self { shape: sizes(&shape), strides: sizes(&strides), array }
    }

    pub(crate) fn array(&self) -> &Retained<MLMultiArray> {
        &self.array
    }

    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    /// Elements between neighbours along each dimension.
    pub fn strides(&self) -> &[usize] {
        &self.strides
    }

    /// `None` for a type this crate doesn't read.
    pub fn element_type(&self) -> Option<ElementType> {
        // SAFETY: plain property read.
        ElementType::from_core_ml(unsafe { self.array.dataType() })
    }

    /// Whether the elements are packed in row-major order without padding.
    pub fn is_dense(&self) -> bool {
        let mut expected = 1;
        self.shape.iter().zip(&self.strides).rev().all(|(&size, &stride)| {
            let packed = stride == expected;
            expected *= size;
            packed
        })
    }

    /// Reads the raw elements, padding included.
    pub fn read<T: Element, R>(&self, read: impl FnOnce(&[T]) -> R) -> Result<R> {
        self.expect_type::<T>()?;
        let result = Cell::new(None);
        let read = Cell::new(Some(read));
        let handler = StackBlock::new(|bytes: NonNull<c_void>, size: NSInteger| {
            // SAFETY: Core ML hands out `size` readable bytes of `T` (checked above),
            // aligned for `T` and valid for the length of this call.
            let elements = unsafe { slice::from_raw_parts(bytes.as_ptr().cast::<T>(), element_count::<T>(size)) };
            if let Some(read) = read.take() {
                result.set(Some(read(elements)));
            }
        });
        // SAFETY: the handler matches the declared signature and runs before this returns.
        unsafe { self.array.getBytesWithHandler(&handler) };
        Ok(result.into_inner().expect("Core ML calls the handler synchronously"))
    }

    /// Writes the raw elements, padding included.
    pub fn write<T: Element, R>(&mut self, write: impl FnOnce(&mut [T]) -> R) -> Result<R> {
        self.expect_type::<T>()?;
        Ok(self.with_bytes_mut(|bytes| {
            let count = bytes.len() / size_of::<T>();
            // SAFETY: the buffer holds `T`s (checked above) and is aligned for them.
            write(unsafe { slice::from_raw_parts_mut(bytes.as_mut_ptr().cast::<T>(), count) })
        }))
    }

    fn with_bytes_mut<R>(&mut self, write: impl FnOnce(&mut [u8]) -> R) -> R {
        let result = Cell::new(None);
        let write = Cell::new(Some(write));
        let handler =
            StackBlock::new(|bytes: NonNull<c_void>, size: NSInteger, _strides: NonNull<NSArray<NSNumber>>| {
                // SAFETY: Core ML hands out `size` writable bytes, valid for the length of
                // this call, and `&mut self` rules out any other access to them.
                let bytes = unsafe { slice::from_raw_parts_mut(bytes.as_ptr().cast::<u8>(), size.max(0) as usize) };
                if let Some(write) = write.take() {
                    result.set(Some(write(bytes)));
                }
            });
        // SAFETY: the handler matches the declared signature and runs before this returns.
        unsafe { self.array.getMutableBytesWithHandler(&handler) };
        result.into_inner().expect("Core ML calls the handler synchronously")
    }

    fn expect_type<T: Element>(&self) -> Result<()> {
        match self.element_type() {
            Some(found) if found == T::TYPE => Ok(()),
            found => Err(Error::ElementType { expected: T::TYPE, found }),
        }
    }
}

fn element_count<T>(bytes: NSInteger) -> usize {
    bytes.max(0) as usize / size_of::<T>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_tensor_is_dense_and_zero() {
        let tensor = Tensor::zeros::<f16>(&[1, 3, 2, 5]).unwrap();
        assert_eq!(tensor.shape(), [1, 3, 2, 5]);
        assert!(tensor.is_dense());
        assert!(tensor.read(|values: &[f16]| values.len() == 30 && values.iter().all(|v| *v == f16::ZERO)).unwrap());
    }

    #[test]
    fn written_elements_read_back() {
        let mut tensor = Tensor::zeros::<f32>(&[2, 3]).unwrap();
        tensor.write(|values: &mut [f32]| values.copy_from_slice(&[1., 2., 3., 4., 5., 6.])).unwrap();
        assert_eq!(tensor.read(<[f32]>::to_vec).unwrap(), [1., 2., 3., 4., 5., 6.]);
    }

    #[test]
    fn reading_the_wrong_type_is_an_error() {
        let tensor = Tensor::zeros::<f32>(&[4]).unwrap();
        assert!(matches!(
            tensor.read(|_: &[f16]| ()),
            Err(Error::ElementType { expected: ElementType::Float16, found: Some(ElementType::Float32) })
        ));
    }
}
