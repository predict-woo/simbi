//! The few vDSP routines the front end uses. They are Apple's rather than plain
//! loops because the reference implementation was verified against their exact
//! rounding.

use std::ffi::{c_int, c_ulong, c_void};
use std::ptr::{self, NonNull};

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vDSP_vmul(a: *const f32, ia: isize, b: *const f32, ib: isize, c: *mut f32, ic: isize, n: c_ulong);
    #[rustfmt::skip]
    fn vDSP_mmul(
        a: *const f32,
        ia: isize,
        b: *const f32,
        ib: isize,
        c: *mut f32,
        ic: isize,
        m: c_ulong,
        n: c_ulong,
        p: c_ulong,
    );
    fn vDSP_mtrans(a: *const f32, ia: isize, c: *mut f32, ic: isize, m: c_ulong, n: c_ulong);
    fn vDSP_DFT_zrop_CreateSetup(previous: *mut c_void, length: c_ulong, direction: c_int) -> *mut c_void;
    fn vDSP_DFT_Execute(
        setup: *const c_void,
        real_in: *const f32,
        imaginary_in: *const f32,
        real_out: *mut f32,
        imaginary_out: *mut f32,
    );
    fn vDSP_DFT_DestroySetup(setup: *mut c_void);
}

const FORWARD: c_int = 1;

/// `out[i] = a[i] * b[i]`
pub fn multiply(a: &[f32], b: &[f32], out: &mut [f32]) {
    assert!(a.len() == out.len() && b.len() == out.len());
    // SAFETY: all three slices hold `out.len()` elements.
    unsafe { vDSP_vmul(a.as_ptr(), 1, b.as_ptr(), 1, out.as_mut_ptr(), 1, out.len() as c_ulong) }
}

/// Row-major matrix product: (`rows` x `inner`) @ (`inner` x `columns`).
pub fn matrix_product(a: &[f32], b: &[f32], rows: usize, inner: usize, columns: usize) -> Vec<f32> {
    assert!(a.len() == rows * inner && b.len() == inner * columns);
    let mut out = vec![0.0; rows * columns];
    // SAFETY: the sizes are checked above.
    unsafe {
        vDSP_mmul(
            a.as_ptr(),
            1,
            b.as_ptr(),
            1,
            out.as_mut_ptr(),
            1,
            rows as c_ulong,
            columns as c_ulong,
            inner as c_ulong,
        );
    }
    out
}

/// The transpose of a row-major (`rows` x `columns`) matrix, written to the start of `out`.
pub fn transpose_into(matrix: &[f32], rows: usize, columns: usize, out: &mut [f32]) {
    assert!(matrix.len() == rows * columns && out.len() >= matrix.len());
    // SAFETY: the sizes are checked above. vDSP counts rows and columns of the result.
    unsafe { vDSP_mtrans(matrix.as_ptr(), 1, out.as_mut_ptr(), 1, columns as c_ulong, rows as c_ulong) }
}

pub fn transpose(matrix: &[f32], rows: usize, columns: usize) -> Vec<f32> {
    let mut out = vec![0.0; matrix.len()];
    transpose_into(matrix, rows, columns, &mut out);
    out
}

pub const DFT_LENGTH: usize = 512;
const HALF: usize = DFT_LENGTH / 2;

/// A forward real DFT of [`DFT_LENGTH`] samples.
pub struct RealDft {
    setup: NonNull<c_void>,
    buffers: Box<DftBuffers>,
}

/// vDSP picks a routine by alignment, and the one it uses when every buffer starts
/// on a 64-byte boundary rounds differently. Left to the allocator, that would make
/// the diarizer's output vary from run to run. Starting 16 bytes past a boundary
/// always selects the routine the reference was verified with.
#[repr(C, align(64))]
struct DftBuffers {
    _offset: [f32; 4],
    even: [f32; HALF],
    odd: [f32; HALF],
    real: [f32; HALF],
    imaginary: [f32; HALF],
}

// SAFETY: the setup is immutable once created; the buffers are only used through `&mut self`.
unsafe impl Send for RealDft {}

impl RealDft {
    pub fn new() -> Self {
        // SAFETY: creating a setup has no preconditions; null means an unsupported length.
        let setup = unsafe { vDSP_DFT_zrop_CreateSetup(ptr::null_mut(), DFT_LENGTH as c_ulong, FORWARD) };
        Self {
            setup: NonNull::new(setup).expect("vDSP supports the DFT length"),
            buffers: Box::new(DftBuffers {
                _offset: [0.0; 4],
                even: [0.0; HALF],
                odd: [0.0; HALF],
                real: [0.0; HALF],
                imaginary: [0.0; HALF],
            }),
        }
    }

    /// The spectrum of `signal` in vDSP's packing: twice the mathematical values,
    /// with the Nyquist term in `imaginary[0]`.
    pub fn forward(&mut self, signal: &[f32; DFT_LENGTH]) -> (&[f32; HALF], &[f32; HALF]) {
        let DftBuffers { even, odd, real, imaginary, .. } = &mut *self.buffers;
        for (i, &[first, second]) in signal.as_chunks().0.iter().enumerate() {
            even[i] = first;
            odd[i] = second;
        }
        // SAFETY: every buffer holds half the setup's length, as a real DFT requires.
        unsafe {
            vDSP_DFT_Execute(
                self.setup.as_ptr(),
                even.as_ptr(),
                odd.as_ptr(),
                real.as_mut_ptr(),
                imaginary.as_mut_ptr(),
            );
        }
        (real, imaginary)
    }
}

impl Drop for RealDft {
    fn drop(&mut self) {
        // SAFETY: created by `vDSP_DFT_zrop_CreateSetup` and destroyed once.
        unsafe { vDSP_DFT_DestroySetup(self.setup.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transposes() {
        assert_eq!(transpose(&[1., 2., 3., 4., 5., 6.], 2, 3), [1., 4., 2., 5., 3., 6.]);
    }

    #[test]
    fn multiplies_matrices() {
        // (1 x 3) @ (3 x 2)
        assert_eq!(matrix_product(&[1., 2., 3.], &[1., 0., 0., 1., 1., 1.], 1, 3, 2), [4., 5.]);
    }

    #[test]
    fn a_constant_signal_only_has_a_dc_term() {
        let mut dft = RealDft::new();
        let (real, imaginary) = dft.forward(&[1.0; DFT_LENGTH]);
        assert_eq!(real[0], 1024.0);
        assert!(real[1..].iter().chain(imaginary).all(|v| v.abs() < 1e-3));
    }

    #[test]
    fn dft_buffers_never_land_on_the_boundary_that_changes_rounding() {
        let dft = RealDft::new();
        assert_eq!(dft.buffers.even.as_ptr().addr() % 64, 16);
    }
}
