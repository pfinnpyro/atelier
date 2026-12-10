# Atelier browser renderer

Atelier renders PDF pages in the browser through WebAssembly. Feed it the
PDF bytes produced by `AtelierDocument.ToPdf()`. The native .NET host
composes the document and the browser renders those same pages.

Build from the repository root with the Rust
`wasm32-unknown-unknown` target and a `wasm-bindgen` CLI version that matches
`Cargo.lock`.

```sh
cargo build --locked --release -p atelier-web --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir out/atelier-web \
  target/wasm32-unknown-unknown/release/atelier_web.wasm
```

Serve the generated JavaScript and WebAssembly files together. Serve the
WebAssembly file with the `application/wasm` content type. Use HTTPS or
localhost.

```js
import init, { AtelierPdf } from "./atelier-web/atelier_web.js";

await init();
const response = await fetch("/documents/manifest.pdf");
if (!response.ok) throw new Error(`Could not load PDF (${response.status})`);

const pdf = new AtelierPdf(new Uint8Array(await response.arrayBuffer()));
try {
    const png = pdf.renderPagePng(0, 96);
    const bitmap = await createImageBitmap(new Blob([png], { type: "image/png" }));
    try {
        const canvas = document.querySelector("canvas");
        canvas.width = bitmap.width;
        canvas.height = bitmap.height;
        canvas.getContext("2d").drawImage(bitmap, 0, 0);
    } finally {
        bitmap.close();
    }
} finally {
    pdf.free();
}
```

Page indices are zero-based. Keep the `AtelierPdf` instance to navigate up
to `pageCount - 1`, and call `free()` when replacing or closing the
document. Each render is synchronous and returns an encoded PNG. Use a
Web Worker to render large pages without blocking the interface. For paper
sizes or zoom levels that exceed the 16-million-pixel browser render limit,
use a lower DPI.
