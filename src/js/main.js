import {
    appWindow,
    decodeFrame,
    exportPng,
    invoke,
    loadImage,
    loadSample,
    pickImage,
    renderFrame,
} from './ipc.js';
import { createControls } from './controls.js';
import { createViewer } from './viewer.js';

const $ = (id) => document.getElementById(id);

const el = {
    caption: $('captionBar'),
    stage: $('canvasStage'),
    viewport: $('viewportContainer'),
    denoisedCanvas: $('denoisedCanvas'),
    originalCanvas: $('originalCanvas'),
    originalClipWrapper: $('originalClipWrapper'),
    splitDivider: $('splitDivider'),
    labelOriginal: $('labelOriginal'),
    labelDenoised: $('labelDenoised'),
    viewportHint: $('viewportHint'),
    zoomLabel: $('zoomLabel'),
    btnZoomIn: $('btnZoomIn'),
    btnZoomOut: $('btnZoomOut'),
    btnZoomFit: $('btnZoomFit'),
    dropZone: $('dropZone'),
    processingOverlay: $('processingOverlay'),
    processingLabel: $('processingLabel'),
    imageDimensions: $('imageDimensions'),
    rawBadge: $('rawBadge'),
    timeBadge: $('processingTimeBadge'),
    hotPixelsCount: $('hotPixelsCount'),
    rawControlsPanel: $('rawControlsPanel'),
    rawSensorInfo: $('rawSensorInfo'),
    btnDownload: $('btnDownload'),
    btnOpenFile: $('btnOpenFile'),
    btnOpenFileHero: $('btnOpenFileHero'),
    btnSampleRaw: $('btnSampleRaw'),
    btnSampleRawHero: $('btnSampleRawHero'),
    toast: $('toastBanner'),
    toastDot: $('toastDot'),
    toastMessage: $('toastMessage'),
    msHot: $('msHot'),
    msChroma: $('msChroma'),
    msLuma: $('msLuma'),
};

const viewer = createViewer({
    viewport: el.viewport,
    canvasStage: el.stage,
    denoisedCanvas: el.denoisedCanvas,
    originalCanvas: el.originalCanvas,
    originalClipWrapper: el.originalClipWrapper,
    splitDivider: el.splitDivider,
    labelOriginal: el.labelOriginal,
    labelDenoised: el.labelDenoised,
    viewportHint: el.viewportHint,
    zoomLabel: el.zoomLabel,
    zoomIn: el.btnZoomIn,
    zoomOut: el.btnZoomOut,
    zoomFit: el.btnZoomFit,
    viewButtons: [...document.querySelectorAll('.view-mode-btn')],
});

let hasImage = false;
let rawMode = false;
let lastWidth = 0;
let lastHeight = 0;

// --- Rendering loop -------------------------------------------------------
// Slider input is debounced, and any request that lands while a render is in
// flight simply bumps the sequence counter so the newest parameters win.
let requestedSeq = 0;
let appliedSeq = 0;
let rendering = false;
let debounceTimer = null;
let overlayDepth = 0;

const controls = createControls(() => {
    scheduleRender(60);
});

function scheduleRender(delay = 60) {
    if (!hasImage) return;
    requestedSeq += 1;
    if (debounceTimer !== null) clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
        debounceTimer = null;
        void pump();
    }, delay);
}

function showProcessing(label) {
    overlayDepth += 1;
    if (label) el.processingLabel.textContent = label;
    el.processingOverlay.classList.remove('hidden');
    el.timeBadge.classList.add('is-busy');
}

function hideProcessing() {
    overlayDepth = Math.max(0, overlayDepth - 1);
    if (overlayDepth === 0) {
        el.processingOverlay.classList.add('hidden');
        el.timeBadge.classList.remove('is-busy');
    }
}

async function pump() {
    if (rendering) return;
    rendering = true;
    showProcessing('Demosaicing & denoising…');

    try {
        while (appliedSeq < requestedSeq) {
            const target = requestedSeq;
            try {
                const buffer = await renderFrame(controls.params);
                if (target !== requestedSeq) {
                    // Newer parameters arrived; drop this frame and re-run.
                    appliedSeq = target;
                    continue;
                }
                const frame = decodeFrame(buffer);
                const resized =
                    frame.header.width !== lastWidth || frame.header.height !== lastHeight;
                lastWidth = frame.header.width;
                lastHeight = frame.header.height;
                viewer.drawFrame(frame, { resized });
                applyRenderMeta(frame.header);
                appliedSeq = target;
            } catch (error) {
                appliedSeq = requestedSeq;
                toast(String(error), 'error');
            }
        }
    } finally {
        rendering = false;
        hideProcessing();
    }

    if (appliedSeq < requestedSeq) void pump();
}

function applyRenderMeta(header) {
    el.timeBadge.textContent = `${Math.round(header.ms)} ms`;
    el.timeBadge.classList.remove('hidden');
    el.hotPixelsCount.textContent = `${header.repaired.toLocaleString()} px`;

    const stages = header.stages || {};
    setStageTime(el.msHot, stages.hot, controls.params.hot.on);
    setStageTime(el.msChroma, stages.chroma, controls.params.chroma.on);
    setStageTime(el.msLuma, stages.luma, controls.params.luma.on);
}

function setStageTime(node, value, enabled) {
    if (!node) return;
    node.textContent = enabled && value ? `${Math.round(value)} ms` : '—';
}

// --- Loading --------------------------------------------------------------
function applyInfo(info) {
    hasImage = true;
    rawMode = info.kind === 'raw';
    lastWidth = 0;
    lastHeight = 0;

    el.dropZone.classList.add('hidden');
    el.imageDimensions.textContent = `${info.width.toLocaleString()} × ${info.height.toLocaleString()} px`;

    if (rawMode) {
        const cfa = info.cfa || 'CFA';
        el.rawBadge.textContent = `DNG ${info.bits}-bit RAW`;
        el.rawBadge.classList.remove('hidden');
        el.rawControlsPanel.classList.remove('hidden');
        el.rawSensorInfo.textContent = `${cfa} • ${info.bits}-bit`;
    } else {
        el.rawBadge.classList.add('hidden');
        el.rawControlsPanel.classList.add('hidden');
    }

    el.btnDownload.disabled = false;
    document.title = `${info.name} — RAW denoise`;
    controls.resetStage('raw');
    controls.syncUI();
}

async function loadPath(path) {
    showProcessing('Reading image…');
    try {
        const info = await loadImage(path);
        applyInfo(info);
        requestedSeq += 1;
        await pump();
        toast(`${info.name} loaded`, 'success');
    } catch (error) {
        toast(String(error), 'error');
    } finally {
        hideProcessing();
    }
}

async function loadSampleImage() {
    showProcessing('Generating ISO-12800 sample…');
    try {
        const info = await loadSample();
        applyInfo(info);
        requestedSeq += 1;
        await pump();
        toast('Simulated high-ISO sample loaded', 'success');
    } catch (error) {
        toast(String(error), 'error');
    } finally {
        hideProcessing();
    }
}

async function openFileDialog() {
    try {
        const path = await pickImage();
        if (path) await loadPath(path);
    } catch (error) {
        toast(String(error), 'error');
    }
}

el.btnOpenFile?.addEventListener('click', openFileDialog);
el.btnOpenFileHero?.addEventListener('click', openFileDialog);
el.btnSampleRaw?.addEventListener('click', loadSampleImage);
el.btnSampleRawHero?.addEventListener('click', loadSampleImage);

el.btnDownload.addEventListener('click', async () => {
    if (!hasImage) return;
    showProcessing('Encoding PNG…');
    try {
        const path = await exportPng(controls.params);
        if (path) toast(`Saved ${path}`, 'success');
    } catch (error) {
        toast(String(error), 'error');
    } finally {
        hideProcessing();
    }
});

// Native drag & drop: Tauri forwards OS file drops as window events.
if (appWindow) {
    appWindow.onDragDropEvent(({ payload }) => {
        const type = payload?.type;
        if (type === 'enter' || type === 'over') {
            el.dropZone.classList.remove('hidden');
            el.dropZone.classList.add('is-dragover');
        } else if (type === 'drop') {
            el.dropZone.classList.remove('is-dragover');
            if (hasImage) el.dropZone.classList.add('hidden');
            const paths = payload.paths || [];
            if (paths.length > 0) void loadPath(paths[0]);
        } else {
            el.dropZone.classList.remove('is-dragover');
            if (hasImage) el.dropZone.classList.add('hidden');
        }
    });
}

// --- Toast ----------------------------------------------------------------
let toastTimer = null;

function toast(message, kind = 'info') {
    el.toastMessage.textContent = message;
    el.toastDot.classList.toggle('toast__dot--error', kind === 'error');
    el.toastDot.classList.toggle('toast__dot--success', kind === 'success');
    el.toast.classList.remove('hidden');

    if (toastTimer !== null) clearTimeout(toastTimer);
    const ttl = kind === 'error' ? 6500 : 3200;
    toastTimer = setTimeout(() => {
        el.toast.classList.add('hidden');
        toastTimer = null;
    }, ttl);
}

// --- Window chrome --------------------------------------------------------
const MAXIMIZE_GLYPH =
    '<rect x="0.5" y="0.5" width="9" height="9" rx="1.2" />';
const RESTORE_GLYPH =
    '<rect x="0.6" y="2.4" width="7" height="7" rx="1" />' +
    '<path d="M2.8 2.4V1.5a0.9 0.9 0 0 1 0.9-0.9h5.4a0.9 0.9 0 0 1 0.9 0.9v5.4a0.9 0.9 0 0 1-0.9 0.9h-0.9" />';

const maxButton = $('winMax');
const maxIcon = $('winMaxIcon');

function syncMaxIcon() {
    if (!appWindow || !maxIcon) return;
    appWindow
        .isMaximized()
        .then((maximized) => {
            maxIcon.innerHTML = maximized ? RESTORE_GLYPH : MAXIMIZE_GLYPH;
            maxIcon.setAttribute(
                'viewBox',
                maximized ? '0 0 10 10' : '0 0 10 10'
            );
        })
        .catch(() => {});
}

if (appWindow) {
    $('winMin')?.addEventListener('click', () => appWindow.minimize());
    maxButton?.addEventListener('click', async () => {
        await appWindow.toggleMaximize();
        syncMaxIcon();
    });
    $('winClose')?.addEventListener('click', () => appWindow.close());
    appWindow.onResized(() => syncMaxIcon());
    syncMaxIcon();
}

// --- Shortcuts ------------------------------------------------------------
window.addEventListener('keydown', (event) => {
    if (!event.ctrlKey || event.altKey) return;
    const key = event.key.toLowerCase();
    if (key === 'o') {
        event.preventDefault();
        void openFileDialog();
    } else if (key === 's') {
        event.preventDefault();
        el.btnDownload.click();
    } else if (key === 'r') {
        event.preventDefault();
        $('btnResetDefaults')?.click();
    } else if (key === '0') {
        event.preventDefault();
        viewer.fit();
    }
});

// Keep the backend list in sync with the compiled engine (also surfaces a hard
// failure early if the native side did not register its handlers).
if (appWindow) {
    invoke('stage_specs').catch((error) => {
        console.error('stage_specs failed', error);
    });
}
