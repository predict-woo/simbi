# Mermaid conformance cases

One folder per diagram type Quiet draws (`src/mermaid.rs`), 15–30 `.mmd` files each: common syntax, styles and `classDef`, comments, Chinese and emoji text, long labels, subgraphs, directions, arrows and shapes, and syntax errors.

- A name starting with `NN-error-` is a source mermaid.js 12.2 rejects; Quiet must show an error for it (with a line and column when it has one), never a blank or a panic.
- A name ending in `-empty-body` may either draw or show an error.
- Every other case must draw, in both looks, within 5 s.

`cargo test --release mermaid::tests::fixtures_conform` checks them all; `FDL_MERMAID_REPORT=<file>` writes a row per case (outcome, time, size). `FDL_MERMAID_DUMP=<dir> cargo test --release mermaid::tests::dump -- --ignored` draws each one to PNG, light and dark, to compare against mermaid.js by eye. Front matter (`---`) has to stay on the first line, so the expectation lives in the file name rather than in the file.
