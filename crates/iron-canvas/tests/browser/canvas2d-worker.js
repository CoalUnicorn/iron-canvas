// The test runner serves the same Wasm module to the page and the worker.
export function render_in_worker(bytes, module) {
    const worker = new Worker(new URL(import.meta.url), { type: "module" });
    const reply = new Promise((resolve, reject) => {
        worker.onmessage = ({ data }) => {
            if (data.error) reject(new Error(data.error));
            else resolve(data.bitmap);
        };
        worker.onerror = (event) => reject(new Error(event.message));
        worker.onmessageerror = () => reject(new Error("Invalid worker reply"));

        // Transfer an owned buffer. Rust still owns the Wasm memory.
        const buffer = bytes.slice().buffer;
        const bindings = new URL("wasm-bindgen-test.js", document.baseURI).href;
        worker.postMessage({ bindings, buffer, module }, [buffer]);
    });
    return reply.finally(() => worker.terminate());
}

if (typeof DedicatedWorkerGlobalScope !== "undefined" && self instanceof DedicatedWorkerGlobalScope) {
    self.onmessage = async ({ data }) => {
        let bitmap;
        try {
            const { default: init, render_worker_test_frame } = await import(data.bindings);
            await init({ module_or_path: data.module });
            bitmap = render_worker_test_frame(new Uint8Array(data.buffer));
            self.postMessage({ bitmap }, [bitmap]);
        } catch (error) {
            bitmap?.close();
            self.postMessage({ error: String(error) });
        }
    };
}
