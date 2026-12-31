use std::ffi::c_longlong;

unsafe extern "C" {
    fn torch_topk_largest(values: *const f32, n: c_longlong, k: c_longlong, out_indices: *mut c_longlong);
}

/// Indices of the `k` largest values, in the order and with the tie-breaking of
/// `torch.topk(..., largest=True, sorted=False)` on the CPU.
pub fn largest(values: &[f32], k: usize) -> Vec<usize> {
    let k = k.min(values.len());
    if k == 0 {
        return Vec::new();
    }
    let mut indices = vec![0; k];
    // SAFETY: `values` holds `n` floats and `indices` has room for `k <= n` results.
    unsafe {
        torch_topk_largest(values.as_ptr(), values.len() as c_longlong, k as c_longlong, indices.as_mut_ptr());
    }
    indices.into_iter().map(|index| index as usize).collect()
}

#[cfg(test)]
mod tests {
    use super::largest;

    #[test]
    fn finds_the_largest_values() {
        let mut indices = largest(&[0.1, 5.0, -2.0, 3.0, 4.0], 3);
        indices.sort_unstable();
        assert_eq!(indices, [1, 3, 4]);
    }

    #[test]
    fn asking_for_more_than_there_is_returns_everything() {
        assert_eq!(largest(&[1.0, 2.0], 5).len(), 2);
        assert!(largest(&[], 5).is_empty());
    }
}
