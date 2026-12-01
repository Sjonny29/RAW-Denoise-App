/**
 * Parameter model and UI binding for the four control groups.
 *
 * Ranges, steps and defaults mirror `engine::params::stage_specs()` so the
 * Rust side stays the single source of truth for what the pipeline accepts.
 */

export const DEFAULTS = {
    hot: { on: true, threshold: 65 },
    chroma: { on: true, strength: 80, detail: 65, neutral: 50, auto_noise: true },
    luma: { on: false, strength: 35 },
    raw: { exposure: 0, shadows: 15, temp: 0, tint: 0 },
};

const SLIDERS = [
    {
        id: 'sliderRawExposure',
        valueId: 'valRawExposure',
        stage: 'raw',
        field: 'exposure',
        min: -2,
        max: 3,
        decimal: true,
        format: (v) => `${v > 0 ? '+' : ''}${v.toFixed(1)} EV`,
    },
    {
        id: 'sliderRawShadows',
        valueId: 'valRawShadows',
        stage: 'raw',
        field: 'shadows',
        min: 0,
        max: 100,
        format: (v) => `${v}%`,
    },
    {
        id: 'sliderRawTemp',
        valueId: 'valRawTemp',
        stage: 'raw',
        field: 'temp',
        min: -50,
        max: 50,
        format: (v) => (v === 0 ? 'Auto' : v > 0 ? `+${v}` : `${v}`),
    },
    {
        id: 'sliderRawTint',
        valueId: 'valRawTint',
        stage: 'raw',
        field: 'tint',
        min: -50,
        max: 50,
        format: (v) => (v > 0 ? `+${v}` : `${v}`),
    },
    {
        id: 'sliderHotThreshold',
        valueId: 'valHotThreshold',
        stage: 'hot',
        field: 'threshold',
        min: 5,
        max: 100,
        format: (v) => `${v}%`,
    },
    {
        id: 'sliderChromaStrength',
        valueId: 'valChromaStrength',
        stage: 'chroma',
        field: 'strength',
        min: 0,
        max: 100,
        format: (v) => `${v}%`,
    },
    {
        id: 'sliderChromaDetail',
        valueId: 'valChromaDetail',
        stage: 'chroma',
        field: 'detail',
        min: 0,
        max: 100,
        format: (v) => `${v}%`,
    },
    {
        id: 'sliderChromaNeutral',
        valueId: 'valChromaNeutral',
        stage: 'chroma',
        field: 'neutral',
        min: 0,
        max: 100,
        format: (v) => `${v}%`,
    },
    {
        id: 'sliderLumaStrength',
        valueId: 'valLumaStrength',
        stage: 'luma',
        field: 'strength',
        min: 0,
        max: 100,
        format: (v) => `${v}%`,
    },
];

const TOGGLES = [
    { id: 'toggleHotPixels', stage: 'hot', dimsControls: false },
    { id: 'toggleChroma', stage: 'chroma', dimsControls: false },
    { id: 'toggleChromaAuto', stage: 'chroma', field: 'auto_noise', dimsControls: false },
    { id: 'toggleLuma', stage: 'luma', dimsControls: true },
];

const copy = (value) => JSON.parse(JSON.stringify(value));

export function createControls(onChange) {
    const params = copy(DEFAULTS);

    const sliders = SLIDERS.map((spec) => {
        const input = document.getElementById(spec.id);
        const value = document.getElementById(spec.valueId);
        const row = input ? input.closest('.control') : null;
        return { ...spec, input, value, row };
    });

    const toggles = TOGGLES.map((spec) => {
        const input = document.getElementById(spec.id);
        const card = input ? input.closest('.card') : null;
        return { ...spec, input, card };
    });

    function paintSlider(spec) {
        if (!spec.input) return;
        const v = params[spec.stage][spec.field];
        spec.input.value = String(v);
        if (spec.value) spec.value.textContent = spec.format(v);
        const pct = ((v - spec.min) / (spec.max - spec.min)) * 100;
        spec.input.style.setProperty('--pct', `${Math.max(0, Math.min(100, pct))}%`);
    }

    function paintEnabled() {
        for (const toggle of toggles) {
            const field = toggle.field ?? 'on';
            if (toggle.input) toggle.input.checked = Boolean(params[toggle.stage][field]);
            if (toggle.field || !toggle.card || !toggle.dimsControls) continue;
            const on = params[toggle.stage].on;
            toggle.card
                .querySelectorAll('.control')
                .forEach((el) => el.classList.toggle('is-disabled', !on));
        }
    }

    function syncUI() {
        sliders.forEach(paintSlider);
        paintEnabled();
    }

    for (const spec of sliders) {
        if (!spec.input) continue;
        spec.input.addEventListener('input', () => {
            const raw = spec.input.value;
            params[spec.stage][spec.field] = spec.decimal
                ? Math.round(parseFloat(raw) * 10) / 10
                : Math.round(parseFloat(raw));
            paintSlider(spec);
            onChange(params);
        });
    }

    for (const toggle of toggles) {
        if (!toggle.input) continue;
        toggle.input.addEventListener('change', () => {
            const field = toggle.field ?? 'on';
            params[toggle.stage][field] = toggle.input.checked;
            paintEnabled();
            onChange(params);
        });
    }

    document.querySelectorAll('[data-reset]').forEach((button) => {
        button.addEventListener('click', () => {
            const key = button.dataset.reset;
            if (!key || !(key in DEFAULTS)) return;
            Object.assign(params[key], copy(DEFAULTS[key]));
            syncUI();
            onChange(params);
        });
    });

    const resetAll = document.getElementById('btnResetDefaults');
    if (resetAll) {
        resetAll.addEventListener('click', () => {
            for (const key of Object.keys(DEFAULTS)) {
                Object.assign(params[key], copy(DEFAULTS[key]));
            }
            syncUI();
            onChange(params);
        });
    }

    syncUI();

    return {
        params,
        syncUI,
        resetStage: (key) => {
            if (!(key in DEFAULTS)) return;
            Object.assign(params[key], copy(DEFAULTS[key]));
        },
        snapshot: () => copy(params),
    };
}
