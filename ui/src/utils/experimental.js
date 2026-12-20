// =============================================================================
// experimental — the UI side of the engine's EXPERIMENTAL knobs
// (shared/simSettings.js).
//
// These are deliberately kept out of the session blob and in their own
// localStorage key: they are a bench setting, not part of a build, and must not
// travel with an exported/imported loadout. A shared build that silently
// carried someone else's experiment would be a trap.
//
// Every default here MUST equal the engine's default, so a fresh browser and a
// fresh worker agree on what "off" means.
// =============================================================================

const KEY = 'csim_experimental';

export const EXPERIMENTAL_DEFAULTS = Object.freeze({
  // "auto"   = "random" everywhere since the dragon patch
  // "random" = U[0.3, 0.7)*CD (specials U[0.1, 0.4)) everywhere
  // "half"   = the midpoint, 0.5*CD (specials 0.25*CD), everywhere
  monsterStartCooldown: 'auto'
  // The engine is always the wasm twin (engine-retirement); an old stored `engine` key is ignored.
});

export function loadExperimental() {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) || 'null');
    return raw && typeof raw === 'object'
      ? { ...EXPERIMENTAL_DEFAULTS, ...raw }
      : { ...EXPERIMENTAL_DEFAULTS };
  } catch {
    return { ...EXPERIMENTAL_DEFAULTS };
  }
}

export function saveExperimental(settings) {
  try {
    localStorage.setItem(KEY, JSON.stringify(settings));
  } catch {
    // Quota or private browsing — the setting still applies this session.
  }
}

// How many knobs are away from their default — drives the cog's indicator, so
// an experiment left on overnight cannot quietly poison tomorrow's numbers.
export function countExperimentsOn(settings) {
  if (!settings) return 0;
  return Object.keys(EXPERIMENTAL_DEFAULTS).filter(
    k => settings[k] !== EXPERIMENTAL_DEFAULTS[k]
  ).length;
}
