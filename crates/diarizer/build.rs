fn main() {
    println!("cargo:rerun-if-changed=native/torch_topk.cpp");
    println!("cargo:rustc-link-lib=framework=Accelerate");
    // Apple's libc++ on purpose: the tie-breaking of its `nth_element` is what
    // the reference implementation was verified with.
    cc::Build::new().cpp(true).std("c++17").opt_level(2).file("native/torch_topk.cpp").compile("torch_topk");
}
