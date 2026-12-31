// The optimiser's scoring and statistics are Rust (rust/src/optimizer/{score,stats}.rs). These hand them to the tools that are still
// JavaScript, under the names those use; each goes with its last caller.

import { call } from '../../shared/wasm.js';

const constants = call('constants', { module: 'score' });
export const { ALL_REPORTED_METRICS, DEFAULT_INSENSITIVITY_EPSILON, DEFAULT_RANK_EPSILON, MAX_DERIVED_EPSILON, ONE_HOUR_NS } = constants;
export const COMPLETION_OBJECTIVES = new Set(constants.COMPLETION_OBJECTIVES);
export const COSTED_OBJECTIVES = new Set(constants.COSTED_OBJECTIVES);
export const OBJECTIVE_METRICS = new Set(constants.OBJECTIVE_METRICS);

export const coefficientOfVariation = (values) => call('score.coefficientOfVariation', { values });
export const noiseAwareEpsilons = (options) => call('score.noiseAwareEpsilons', { options });
export const costsKnown = (consumableCosts, dropCreditCosts) => call('score.costsKnown', { consumableCosts, dropCreditCosts });
export const reportedMetricsFor = (target) => call('score.reportedMetricsFor', { target });
export const defaultObjective = (options) => call('score.defaultObjective', { options });
export const objectiveSaturation = (objective, baselineValue) => call('score.objectiveSaturation', { objective, baselineValue });
export const computeDeltas = (metrics, baseline) => call('score.computeDeltas', { metrics, baseline });
export const pairedComparison = (candidateSamples, baselineSamples, options) => call('stats.pairedComparison', { candidateSamples, baselineSamples, options });

/** The caller's own entries, best first; only what the ranking reads goes over. */
export const rankResults = (results, options) => call('score.rankResults', {
  results: results.map(({ id, metrics, conditionCount, changedFromBaseline }, index) => ({ id, metrics, conditionCount, changedFromBaseline, index })),
  options,
}).map(({ index }) => results[index]);

export const insensitiveValues = (sweep, best, options) => {
  const entry = ({ value, metrics }) => ({ value, metrics });
  return call('score.insensitiveValues', { sweep: sweep.map(entry), best: entry(best), options });
};
