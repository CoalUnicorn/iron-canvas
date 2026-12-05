# Bindings

Language-specific adapters for Iron Canvas live here. Each adapter keeps its
host-facing API separate from the renderer's core Rust API.

- `wasm/` contains the `wasm-bindgen` workbook renderer. It packs the IronCalc
  engine and the Canvas2D renderer into one WebAssembly module.
- `nodejs/` and `python/` are reserved for future Node.js and Python adapters;
  those bindings are not implemented yet.

The [React example](../examples/react/) uses the package in `bindings/wasm/pkg`
as a local npm dependency. The example has no Rust crate of its own.
