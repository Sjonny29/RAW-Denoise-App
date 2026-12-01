const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

export function createViewer(refs) {
    const {
        viewport,
        canvasStage,
        denoisedCanvas,
        originalCanvas,
        originalClipWrapper,
        splitDivider,
        labelOriginal,
        labelDenoised,
        viewportHint,
        zoomLabel,
        viewButtons,
    } = refs;

    const denCtx = denoisedCanvas.getContext('2d', { alpha: false });
    const origCtx = originalCanvas.getContext('2d', { alpha: false });

    const state = {
        hasImage: false,
        view: 'split',
        split: 50,
        zoom: 1,
        panX: 0,
        panY: 0,
        draggingSplit: false,
        panning: false,
        startX: 0,
        startY: 0,
    };

    function applyTransform() {
        canvasStage.style.transform = `translate(${state.panX}px, ${state.panY}px) scale(${state.zoom})`;
        zoomLabel.textContent = `${Math.round(state.zoom * 100)}%`;
        applySplitClip();
    }

    function fit() {
        if (!state.hasImage) return;
        const rect = viewport.getBoundingClientRect();
        const padW = Math.max(100, rect.width - 32);
        const padH = Math.max(100, rect.height - 32);
        const scaleX = padW / denoisedCanvas.width;
        const scaleY = padH / denoisedCanvas.height;
        state.zoom = Math.min(1, Math.min(scaleX, scaleY));
        state.panX = 0;
        state.panY = 0;
        applyTransform();
    }

    // The divider lives in viewport space while the clip lives in image space,
    // so convert one into the other to keep them locked at any zoom or pan.
    function applySplitClip() {
        if (state.view !== 'split' || !state.hasImage) return;
        const containerRect = viewport.getBoundingClientRect();
        const imageRect = originalClipWrapper.getBoundingClientRect();
        if (!containerRect.width || !imageRect.width) return;

        const splitX = containerRect.left + containerRect.width * (state.split / 100);
        const frac = clamp((splitX - imageRect.left) / imageRect.width, 0, 1);
        originalClipWrapper.style.clipPath = `inset(0 ${(1 - frac) * 100}% 0 0)`;
        splitDivider.style.left = `${state.split}%`;
    }

    function updateViewModeUI() {
        viewButtons.forEach((btn) => {
            btn.classList.toggle('is-active', btn.dataset.view === state.view);
        });

        if (!state.hasImage) {
            labelOriginal.classList.add('hidden');
            labelDenoised.classList.add('hidden');
            splitDivider.classList.add('hidden');
            return;
        }

        if (state.view === 'split') {
            splitDivider.classList.remove('hidden');
            labelOriginal.classList.remove('hidden');
            labelDenoised.classList.remove('hidden');
            applySplitClip();
        } else if (state.view === 'denoised') {
            splitDivider.classList.add('hidden');
            labelOriginal.classList.add('hidden');
            labelDenoised.classList.remove('hidden');
            originalClipWrapper.style.clipPath = 'inset(0 100% 0 0)';
        } else {
            splitDivider.classList.add('hidden');
            labelOriginal.classList.remove('hidden');
            labelDenoised.classList.add('hidden');
            originalClipWrapper.style.clipPath = 'inset(0 0% 0 0)';
        }
    }

    function prepareImage(width, height) {
        denoisedCanvas.width = width;
        denoisedCanvas.height = height;
        originalCanvas.width = width;
        originalCanvas.height = height;

        state.hasImage = true;
        viewportHint.classList.remove('hidden');
        viewport.classList.add('is-pannable');
        updateViewModeUI();
    }

    function putPixels(canvas, ctx, width, height, pixels) {
        if (canvas.width !== width || canvas.height !== height) {
            canvas.width = width;
            canvas.height = height;
        }
        ctx.putImageData(new ImageData(pixels, width, height), 0, 0);
    }

    function drawFrame(frame, { resized }) {
        const { header, denoised, original } = frame;
        const first = !state.hasImage;

        if (first) prepareImage(header.width, header.height);

        putPixels(denoisedCanvas, denCtx, header.width, header.height, denoised);
        if (original) {
            putPixels(originalCanvas, origCtx, header.width, header.height, original);
        }
        updateViewModeUI();
        if (resized || first) fit();
    }

    // --- Pointer interaction -------------------------------------------------
    splitDivider.addEventListener('mousedown', (e) => {
        e.stopPropagation();
        state.draggingSplit = true;
    });

    viewport.addEventListener('mousedown', (e) => {
        if (!state.hasImage || state.draggingSplit) return;
        state.panning = true;
        state.startX = e.clientX - state.panX;
        state.startY = e.clientY - state.panY;
        viewport.classList.add('is-panning');
    });

    window.addEventListener('mousemove', (e) => {
        if (state.draggingSplit) {
            const rect = viewport.getBoundingClientRect();
            state.split = clamp(((e.clientX - rect.left) / rect.width) * 100, 0, 100);
            updateViewModeUI();
        } else if (state.panning) {
            state.panX = e.clientX - state.startX;
            state.panY = e.clientY - state.startY;
            applyTransform();
        }
    });

    window.addEventListener('mouseup', () => {
        state.draggingSplit = false;
        state.panning = false;
        viewport.classList.remove('is-panning');
    });

    viewport.addEventListener(
        'wheel',
        (e) => {
            if (!state.hasImage) return;
            e.preventDefault();
            const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
            state.zoom = clamp(state.zoom * factor, 0.1, 8);
            applyTransform();
        },
        { passive: false }
    );

    refs.zoomIn.addEventListener('click', () => {
        if (!state.hasImage) return;
        state.zoom = Math.min(8, state.zoom * 1.25);
        applyTransform();
    });

    refs.zoomOut.addEventListener('click', () => {
        if (!state.hasImage) return;
        state.zoom = Math.max(0.1, state.zoom / 1.25);
        applyTransform();
    });

    refs.zoomFit.addEventListener('click', fit);

    viewButtons.forEach((btn) => {
        btn.addEventListener('click', () => {
            state.view = btn.dataset.view;
            updateViewModeUI();
        });
    });

    if (window.ResizeObserver) {
        new ResizeObserver(() => applySplitClip()).observe(viewport);
    } else {
        window.addEventListener('resize', applySplitClip);
    }

    return {
        state,
        fit,
        prepareImage,
        drawFrame,
        updateViewModeUI,
        pixelWidth: () => denoisedCanvas.width,
        pixelHeight: () => denoisedCanvas.height,
    };
}
