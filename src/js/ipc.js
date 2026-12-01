const tauri = window.__TAURI__;

export const hasTauri = !!tauri;
export const invoke = tauri ? tauri.core.invoke : async () => {
    throw new Error('The native backend is unavailable.');
};

export const appWindow = tauri ? tauri.window.getCurrentWindow() : null;

export function onEvent(name, handler) {
    if (!tauri) return;
    tauri.event.listen(name, handler);
}

export const stageSpecs = () => invoke('stage_specs');
export const pickImage = () => invoke('pick_image');
export const loadImage = (path) => invoke('load_image', { path });
export const loadSample = () => invoke('load_sample');
export const renderFrame = (params) => invoke('render', { params });
export const exportPng = (params) => invoke('export_png', { params });

/**
 * Frames arrive as: u32 header length | JSON header | RGBA denoised |
 * [RGBA original]. Splitting views keeps the pixel copy out of the JSON path.
 */
export function decodeFrame(buffer) {
    const bytes =
        buffer instanceof ArrayBuffer
            ? new Uint8Array(buffer)
            : new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const headerLength = view.getUint32(0, true);
    const header = JSON.parse(
        new TextDecoder().decode(bytes.subarray(4, 4 + headerLength))
    );
    const base = bytes.byteOffset + 4 + headerLength;
    const pixelCount = header.width * header.height;

    const denoised = new Uint8ClampedArray(bytes.buffer, base, pixelCount * 4);
    let original = null;
    if (header.hasOriginal) {
        original = new Uint8ClampedArray(
            bytes.buffer,
            base + header.origOffset,
            pixelCount * 4
        );
    }
    return { header, denoised, original };
}
