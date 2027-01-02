// H0: one configuration and one criterion per capture. See MESSPROTOKOLL.md.
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const stems = ['vocals', 'drums', 'bass', 'other'];
const modes = ['prepare', 'on-load', 'on-demand'];
const phases = ['cold', 'warm'];

function check(ok, field) {
  if (!ok) throw new Error(`Fehlende oder ungültige Messdaten (${field})`);
}

function fields(data, keys, label) {
  check(data && typeof data === 'object' && !Array.isArray(data)
    && Object.keys(data).length === keys.length && keys.every(k => Object.hasOwn(data, k)), label);
}

const text = v => typeof v === 'string' && v.trim() !== '' && v === v.trim();
const hash = v => text(v) && /^[0-9a-f]{64}$/.test(v);
const count = v => Number.isSafeInteger(v) && v >= 0;
const positive = v => Number.isFinite(v) && v > 0;

// Use the decimal spelling of each finite input, without an epsilon or
// rounding before comparison. 1e-324 covers Number.MIN_VALUE (5e-324).
// One extra decimal place keeps the mean of two middle scores exact.
const decimalPlaces = 325;
function units(value) {
  const [mantissa, exponent = 0] = String(value).split('e');
  const [whole, fraction = ''] = mantissa.split('.');
  return BigInt(whole + fraction) * 10n ** BigInt(decimalPlaces + Number(exponent) - fraction.length);
}

const one = units(1);
const fromUnits = value => Number(`${value}e-${decimalPlaces}`);

function validateContext(c, measured) {
  const labels = ['runId', 'build', 'os', 'arch', 'cpu', 'simd', 'gpu', 'driver', 'runtime',
    'interface', 'model', 'backend', 'profile', 'corpus', 'mode'];
  if (measured && ['on-load', 'on-demand'].includes(c?.mode) && Object.hasOwn(c, 'deviceKey')) {
    check(proof(c.deviceKey), 'deviceKey');
    labels.push('deviceKey');
  }
  const numbers = ['cores', 'ramMiB', 'sampleRate', 'bufferFrames', 'decks', 'jobs', 'vramMiB'];
  fields(c, [...labels, ...numbers, 'weightsSha256'], 'context');
  for (const key of labels) check(text(c[key]), key);
  for (const key of numbers) check(count(c[key]), key);
  check(c.cores && c.ramMiB && c.sampleRate && c.bufferFrames, 'hardware');
  check([2, 4].includes(c.decks) && modes.includes(c.mode), 'decks/mode');
  if (measured) check(c.model.toLowerCase() !== 'none', 'model');
  if (c.mode !== 'prepare') {
    check(c.jobs > 0 && c.backend.toLowerCase() !== 'none', 'jobs/backend');
    if (measured) check(c.runtime.toLowerCase() !== 'none', 'runtime');
  }
  check(hash(c.weightsSha256), 'weightsSha256');
}

function audibleMs(row, context) {
  check(count(row.triggerFrame) && count(row.audibleFrame)
    && row.audibleFrame > row.triggerFrame, 'loopback frames');
  return (row.audibleFrame - row.triggerFrame) * 1000 / context.sampleRate;
}

// Limits apply to the unrounded nearest rank or maximum, never to a pooled average.
const plans = {
  'SC-H02': {
    groups: ['play', 'seek', 'loop', 'tempo', 'keylock'], source: 'impulse',
    keys: stems, limits: { driftSamples: { max: 1 } },
    values(row) {
      const offsets = stems.map(k => row[k]);
      check(offsets.every(Number.isSafeInteger), 'offsets');
      return { driftSamples: Math.max(0, ...offsets) - Math.min(0, ...offsets) };
    },
  },
  'SC-H03': {
    mode: 'prepare', groups: ['cache-hit/mc4000', 'cache-hit/keyboard'], source: 'loopback',
    keys: ['triggerFrame', 'audibleFrame'], limits: { latencyMs: { p95: 50, max: 100 } },
    values: (row, c) => ({ latencyMs: audibleMs(row, c) }),
  },
  'SC-H04': {
    mode: 'prepare', groups: ['cache-hit'], source: 'monotonic',
    keys: ['deckReadyMs', 'stemReadyMs'], limits: { extraMs: { p95: 250 } },
    values({ deckReadyMs, stemReadyMs }) {
      check(positive(deckReadyMs) && positive(stemReadyMs), 'ready');
      const delay = stemReadyMs > deckReadyMs ? units(stemReadyMs) - units(deckReadyMs) : 0n;
      return { extraMs: { numerator: delay, denominator: one } };
    },
  },
  'SC-H05': {
    mode: 'on-load', groups: phases, source: 'monotonic',
    keys: ['durationMs', 'windowMs', 'completeMs'],
    limits: { windowMs: { p95: 2000 }, completeMs: { max: 60000 } },
    values({ durationMs, windowMs, completeMs }) {
      check(durationMs === 240000 && positive(windowMs) && positive(completeMs)
        && windowMs <= completeMs, 'on-load');
      return { windowMs, completeMs };
    },
  },
  'SC-H06': {
    mode: 'on-demand', groups: phases, source: 'loopback',
    keys: ['triggerFrame', 'audibleFrame', 'processingMs', 'audioMs'],
    limits: { latencyMs: { p95: 1000, max: 2000 }, rtf: { max: 0.8 } },
    values(row, c) {
      check(positive(row.processingMs) && positive(row.audioMs), 'RTF');
      const rtf = { numerator: units(row.processingMs), denominator: units(row.audioMs) };
      return { latencyMs: audibleMs(row, c), rtf };
    },
  },
};

const order = (a, b) => a < b ? -1 : a > b ? 1 : 0;

// Each series contains either numbers or exact fractions. Only divide for display.
function compare(a, b) {
  if (typeof a === 'number') return a - b;
  const right = typeof b === 'number' ? { numerator: units(b), denominator: one } : b;
  return order(a.numerator * right.denominator, right.numerator * a.denominator);
}

function reported(value) {
  if (typeof value === 'number') return value;
  return fromUnits(value.numerator * one / value.denominator);
}

function summarize(rows, limits, group, violations) {
  const metrics = {};
  for (const name of Object.keys(rows[0])) {
    const values = rows.map(r => r[name]).sort(compare);
    const n = values.length;
    const result = { p95: values[Math.ceil(95 * n / 100) - 1], max: values.at(-1) };
    metrics[name] = { n, p95: reported(result.p95), max: reported(result.max) };
    check(Number.isFinite(metrics[name].p95) && Number.isFinite(metrics[name].max), name);
    for (const [stat, limit] of Object.entries(limits[name] ?? {})) {
      if (compare(result[stat], limit) > 0) violations.push(`${group}/${name}/${stat} > ${limit}`);
    }
  }
  return metrics;
}

function median(values) {
  values.sort(order);
  const mid = Math.floor(values.length / 2);
  return values.length % 2 ? values[mid] : (values[mid - 1] + values[mid]) / 2n;
}

// One paired SI-SDR comparison per track, not repeated latency trials.
function quality(data, source, violations) {
  const { tracks, series } = data;
  fields(series, ['reference'], 'series');
  const genres = ['merengue', 'bachata', 'salsa', 'reggaeton', 'pop', 'rock'];
  const types = Object.values(tracks);
  check(genres.every(g => types.filter(t => t === g).length >= 2), 'corpus');
  fields(series.reference, Object.keys(tracks), 'track coverage');
  const scores = Object.values(series.reference);
  for (const row of scores) {
    fields(row, ['source', ...stems], 'quality');
    check(row.source === source, 'source');
  }
  const metrics = {};
  for (const stem of stems) {
    const db = [], gain = [];
    for (const row of scores) {
      const pair = row[stem];
      fields(pair, ['estimateDb', 'mixDb'], stem);
      check(Number.isFinite(pair.estimateDb) && Number.isFinite(pair.mixDb)
        && Number.isFinite(pair.estimateDb - pair.mixDb), stem);
      const estimate = units(pair.estimateDb);
      db.push(estimate);
      gain.push(estimate - units(pair.mixDb));
    }
    const medianDb = median(db), medianGainDb = median(gain);
    const improved = gain.filter(d => d > 0n).length;
    metrics[stem] = {
      n: db.length, medianDb: fromUnits(medianDb), medianGainDb: fromUnits(medianGainDb), improved,
    };
    if (medianDb < 0n || medianGainDb < units(3) || improved * 4 < db.length * 3) violations.push(stem);
  }
  return metrics;
}

// SC-H07: count each fixed-size callback once, including the final buffer
// crossing a minute boundary. Never take the p95 of minute percentiles.
function callbackTimes(histogram, c, frames) {
  check(Array.isArray(histogram) && histogram.length, 'callbackNs');
  const rate = BigInt(c.sampleRate), buffer = BigInt(c.bufferFrames);
  const expected = (BigInt(frames) + buffer - 1n) / buffer;
  const deadline = buffer * 1000000000n;
  let n = 0, p95 = 0, max = 0, misses = 0;
  for (const pair of histogram) {
    check(Array.isArray(pair) && pair.length === 2, 'callbackNs');
    const [ns, frequency] = pair;
    check(count(ns) && ns > max && count(frequency) && frequency > 0, 'callbackNs');
    max = ns;
    n += frequency;
    check(count(n), 'callbacks');
    if (!p95 && BigInt(n) * 100n >= expected * 95n) p95 = ns;
    if (BigInt(ns) * rate > deadline) misses += frequency;
  }
  check(BigInt(n) === expected, 'callback coverage');
  return { n, p95, max, deadlineNs: Number(deadline) / c.sampleRate, misses };
}

function endurance(data, measured, violations) {
  const { context: c, series, tracks } = data;
  fields(series, ['run', 'minutes', 'callbackNs'], 'series');
  const { run, minutes } = series;
  check(['baseline', 'performance'].includes(run), 'run');
  check(Array.isArray(minutes) && minutes.length >= (run === 'baseline' ? 60 : 240), 'minutes');
  if (measured) check(proof(data.captureSha256) && proof(c.weightsSha256), 'evidence');
  const frames = minutes.length * 60 * c.sampleRate;
  check(count(frames), 'duration');
  const callbackNs = callbackTimes(series.callbackNs, c, frames);
  if (callbackNs.misses) violations.push('deadline');
  const actions = ['pads', 'loops', 'seeks', 'backgroundJobs'];
  const faults = ['underruns', 'dropouts', 'clipping', 'wrongDeck'];
  const activeMinutes = Object.fromEntries([...actions, 'changes'].map(k => [k, 0]));
  const seen = new Set();
  let playingFrames = 0, lastActive;
  const resources = Array.from(minutes, (row, i) => {
    const key = 'minute/' + (i + 1);
    fields(row, ['source', 'firstFrame', 'playingFrames', 'decks', 'cpuPercent', 'ramMiB',
      'vramMiB', ...actions, ...faults], key);
    check(row.source === (measured ? 'playback' : 'synthetic'), 'source');
    check(row.firstFrame === i * 60 * c.sampleRate
      && count(row.playingFrames) && row.playingFrames <= 60 * c.sampleRate, key);
    playingFrames += row.playingFrames;
    check(Array.isArray(row.decks) && row.decks.length === c.decks, key);
    for (const id of row.decks) {
      check(text(id) && Object.hasOwn(tracks, id), 'track');
      if (row.playingFrames) seen.add(id);
    }
    if (row.playingFrames) {
      if (lastActive && row.decks.some((id, j) => id !== lastActive[j])) activeMinutes.changes++;
      lastActive = row.decks;
    }
    for (const name of [...actions, ...faults]) {
      check(count(row[name]), name);
      if (!row[name]) continue;
      if (faults.includes(name)) violations.push(key + '/' + name);
      else if (row.playingFrames) activeMinutes[name]++;
    }
    const { cpuPercent, ramMiB, vramMiB } = row;
    check(Number.isFinite(cpuPercent) && cpuPercent >= 0 && cpuPercent <= 100
      && positive(ramMiB) && Number.isFinite(vramMiB) && vramMiB >= 0
      && vramMiB <= c.vramMiB && (vramMiB === 0 || c.gpu.toLowerCase() !== 'none'), 'resources');
    return { cpuPercent, ramMiB, vramMiB };
  });
  check(playingFrames >= (run === 'baseline' ? 60 : 240) * 60 * c.sampleRate, 'playing time');
  check(seen.size === Object.keys(tracks).length, 'track coverage');
  for (const [name, value] of Object.entries(activeMinutes)) {
    if (value < 2) violations.push('activity/' + name);
  }
  return { run, minutes: minutes.length, frames, playingFrames, callbackNs, activeMinutes,
    resources: summarize(resources, {}, run, violations) };
}

/** Validate a complete series. The caller must select the input channel explicitly. */
export function evaluate(data, kind) {
  check(['synthetic', 'measurement'].includes(kind) && data?.kind === kind, 'kind');
  const measured = kind === 'measurement';
  const keys = ['kind', 'sc', 'context', 'tracks', 'series'];
  if (measured) keys.push('captureSha256');
  if (!['SC-H07', 'SC-H11'].includes(data.sc)) keys.push('repetitions');
  fields(data, keys, 'document');
  if (measured) check(hash(data.captureSha256), 'captureSha256');
  const { sc, context, tracks, repetitions, series } = data;
  validateContext(context, measured);
  if (measured) check(context.runId !== 'fixture' && context.corpus !== 'fixture', 'fixture');
  check(tracks && typeof tracks === 'object' && !Array.isArray(tracks)
    && Object.keys(tracks).every(text) && Object.values(tracks).every(text)
    && new Set(Object.values(tracks).map(t => t.toLowerCase())).size >= 2, 'tracks');
  const violations = [];
  const report = { kind, sc, context, tracks, release: false, violations };
  if (measured) report.captureSha256 = data.captureSha256;
  if (sc === 'SC-H07') {
    report.metrics = endurance(data, measured, violations);
    return report;
  }
  if (sc === 'SC-H11') {
    report.metrics = quality(data, measured ? 'reference' : 'synthetic', violations);
    return report;
  }
  check(text(sc) && Object.hasOwn(plans, sc), 'sc');
  const plan = plans[sc];
  check(!plan.mode || context.mode === plan.mode, 'mode');
  check(count(repetitions) && repetitions >= 30, 'repetitions');
  fields(series, plan.groups, 'series');
  report.metrics = {};
  for (const group of plan.groups) {
    const samples = series[group];
    check(Array.isArray(samples) && samples.length === repetitions, group);
    const keys = ['trial', 'track', 'source', ...plan.keys];
    // Keep the observed state from the capture independent of the requested group.
    const inference = measured && phases.includes(group);
    if (inference) keys.push('cacheHit', 'modelLoaded');
    if (inference && sc === 'SC-H06') keys.push('playing');
    const seen = new Set();
    const rows = Array.from(samples, (row, i) => {
      fields(row, keys, `${group}/${i + 1}`);
      check(row.trial === i + 1 && text(row.track) && Object.hasOwn(tracks, row.track), 'trial/track');
      check(row.source === (measured ? plan.source : 'synthetic'), 'source');
      if (inference) {
        check(row.cacheHit === false && row.modelLoaded === (group === 'warm'), group);
        if (sc === 'SC-H06') check(row.playing === true, 'playing');
      }
      seen.add(row.track);
      return plan.values(row, context);
    });
    check(seen.size === Object.keys(tracks).length, `${group}/track coverage`);
    report.metrics[group] = summarize(rows, group === 'cold' ? {} : plan.limits, group, violations);
  }
  return report;
}

// SC-H11/13. Evidence indexes are local, pseudonymous and tied to one
// immutable measurement. Authenticity and license interpretation stay manual.
const aspects = ['bleed', 'transients', 'bass', 'groove', 'vocals', 'boundaries'];
const roles = ['weights', 'runtime', 'decoder', 'application'];
const digest = value => createHash('sha256').update(JSON.stringify(value)).digest('hex');
const proof = value => hash(value) && !/^0+$/.test(value);

function rights(record, key, violations, scope) {
  fields(record, ['reviewer', 'date', 'scope', 'evidenceSha256', 'allowed'], key);
  check(text(record.reviewer) && record.scope === scope
    && typeof record.allowed === 'boolean' && proof(record.evidenceSha256), key);
  const date = Date.parse(record.date);
  check(text(record.date) && /^\d{4}-\d\d-\d\d$/.test(record.date) && Number.isFinite(date)
    && new Date(date).toISOString().slice(0, 10) === record.date, key);
  if (!record.allowed) violations.push(key);
}

function listening(rows, id, panel, violations) {
  fields(rows, panel, id);
  const byPerson = panel.map(person => rows[person]);
  for (const [i, row] of byPerson.entries()) {
    const key = 'listening/' + id + '/' + panel[i];
    fields(row, ['blind', 'randomized', 'unclipped', 'gainOnly', 'notesSha256',
      'roles', 'scores', 'verdict', 'recheckSha256'], key);
    for (const name of ['blind', 'randomized', 'unclipped', 'gainOnly']) {
      check(typeof row[name] === 'boolean', key);
      if (!row[name]) violations.push(key + '/' + name);
    }
    check(proof(row.notesSha256), key);
    fields(row.roles, stems, key);
    for (const stem of stems) {
      const pair = row.roles[stem];
      fields(pair, ['soloLU', 'mutedLU', 'frame'], key);
      check(count(pair.frame), key);
      for (const mode of ['soloLU', 'mutedLU']) {
        check(Number.isFinite(pair[mode]), key);
        if (Math.abs(pair[mode]) > 0.2) violations.push(key + '/' + stem + '/' + mode);
      }
    }
    fields(row.scores, aspects, key);
    const values = aspects.map(a => row.scores[a]);
    check(values.every(v => Number.isInteger(v) && v >= 1 && v <= 5), key);
    check(['usable', 'open', 'unusable'].includes(row.verdict), key);
    check(row.recheckSha256 === null || proof(row.recheckSha256), key);
    if (row.verdict !== 'usable' || (values.includes(1) && !row.recheckSha256)) {
      violations.push(key + '/veto');
    }
  }
  for (const aspect of aspects) {
    if (byPerson.map(row => row.scores[aspect]).sort(order)[1] < 3) {
      violations.push('listening/' + id + '/' + aspect);
    }
  }
}

function reviewProfile(data, mode) {
  const scope = 'local-' + mode;
  fields(data, ['version', 'measurement', 'evidence'], mode);
  check(data.version === 1 && data.measurement?.sc === 'SC-H11', 'SC-H11');
  const report = evaluate(data.measurement, 'measurement');
  const { context: c, tracks, violations } = report;
  check(c.mode === mode && c.jobs > 0 && c.backend.toLowerCase() !== 'none'
    && c.runtime.toLowerCase() !== 'none' && proof(c.weightsSha256) && proof(report.captureSha256), mode);
  const e = data.evidence;
  fields(e, ['measurementSha256', 'components', 'panel', 'seedSha256', 'keySha256',
    'protocolSha256', 'recordings'], 'evidence');
  check(e.measurementSha256 === digest(data.measurement), 'measurementSha256');
  fields(e.components, roles, 'components');
  for (const key of roles) rights(e.components[key], 'rights/' + key, violations, scope);
  check(Array.isArray(e.panel) && e.panel.length === 3
    && e.panel.every(p => text(p) && /^[a-z0-9_-]+$/.test(p))
    && new Set(e.panel).size === 3, 'panel');
  check(proof(e.seedSha256) && proof(e.keySha256) && e.keySha256 !== e.seedSha256
    && proof(e.protocolSha256), 'protocol');
  fields(e.recordings, Object.keys(tracks), 'recordings');
  const mixes = new Set(), recordings = new Set();
  for (const [id, r] of Object.entries(e.recordings)) {
    fields(r, ['rights', 'genre', 'mixSha256', 'references', 'listening'], id);
    check(r.genre === tracks[id] && proof(r.mixSha256) && !mixes.has(r.mixSha256), id);
    mixes.add(r.mixSha256);
    fields(r.references, stems, id);
    const refs = Object.values(r.references);
    check(refs.every(proof) && new Set([...refs, r.mixSha256]).size === 5, id);
    // A changed mix header or reordered roles cannot create a new recording.
    const recording = refs.sort().join(':');
    check(!recordings.has(recording), 'duplicate reference recording');
    recordings.add(recording);
    rights(r.rights, 'rights/track/' + id, violations, scope);
    listening(r.listening, id, e.panel, violations);
  }
  return { ...report, evidenceSha256: digest(e), scope,
    requiresManualReview: true, release: false };
}

/** Validate profiles separately. Device grants require separate human review. */
export function reviewPrepare(data) {
  return reviewProfile(data, 'prepare');
}

const deniedCases = ['negativeProbe', 'missingBackend', 'missingModel', 'failedBenchmark', 'overrideAttempt'];
const faultCases = [...deniedCases, 'outOfMemory', 'workerFailure', 'suspend', 'deviceChange',
  'underrun', 'modeChange', 'overload', 'seek', 'unload'];

// Continuous no-cache stream on the actual deck. Count only new source
// frames per step, excluding the 16-hop overlap and both context margins.
function sustained(value, context, evidence, violations) {
  fields(value, ['deviceKey', 'traceSha256', 'rate', 'channels', 'decks', 'segments'], 'sustained');
  check(value.deviceKey === context.deviceKey && value.decks === context.decks
    && value.rate === 44100 && value.channels === 2, 'deck clock');
  check(proof(value.traceSha256) && !evidence.has(value.traceSha256), 'sustained trace');
  evidence.add(value.traceSha256);
  const step = 108 * 4096;
  const rows = value.segments;
  check(Array.isArray(rows) && rows.length >= 30, 'segments');
  const metrics = rows.map((row, i) => {
    fields(row, ['startFrame', 'frames', 'processingNs', 'playing', 'cacheHit',
      'modelLoaded', 'includesDecode', 'includesHandoff', 'synchronous'], 'segment');
    check(count(row.startFrame) && row.startFrame % 4096 === 0 && row.frames === step
      && row.startFrame === rows[0].startFrame + i * step && row.startFrame + step <= 44100 * 3600,
    'segment clock');
    check(count(row.processingNs) && row.processingNs > 0 && row.playing === true
      && row.cacheHit === false && row.modelLoaded === true && row.includesDecode === true
      && row.includesHandoff === true, 'segment measurement');
    check(typeof row.synchronous === 'boolean', 'synchronous');
    if (!row.synchronous) violations.push('SC-H06/segment/' + i + '/synchronous');
    return { rtf: { numerator: BigInt(row.processingNs) * 44100n,
      denominator: BigInt(step) * 1000000000n } };
  });
  return summarize(metrics, { rtf: { max: 0.8 } }, 'SC-H06/sustained', violations);
}

function reviewInference(data, mode) {
  const live = mode === 'on-demand';
  const keys = ['version', 'deviceKey', 'quality', 'latency', 'soak', 'faults'];
  const hasPerformance = Object.hasOwn(data, 'performance');
  if (hasPerformance) keys.push('performance');
  if (live) keys.push('sustained');
  fields(data, keys, mode);
  check(data.version === 1 && proof(data.deviceKey), 'deviceKey');
  const quality = reviewProfile(data.quality, mode);
  const latency = evaluate(data.latency, 'measurement');
  const soak = evaluate(data.soak, 'measurement');
  check(latency.sc === (live ? 'SC-H06' : 'SC-H05') && soak.sc === 'SC-H07' && soak.metrics.run === 'baseline', 'latency/soak');
  const performance = hasPerformance ? evaluate(data.performance, 'measurement') : null;
  if (performance) check(performance.sc === 'SC-H07' && performance.metrics.run === 'performance', 'performance');
  const context = quality.context;
  check(context.jobs === 1, 'jobs');
  check(context.deviceKey === data.deviceKey, 'deviceKey');
  const captures = [quality, latency, soak];
  if (performance) captures.push(performance);
  for (const { context: other } of captures.slice(1)) {
    // Different test material and run identifiers, identical system under test.
    for (const key of Object.keys(context)) {
      if (!['runId', 'corpus'].includes(key)) check(other[key] === context[key], key);
    }
  }
  check(new Set(captures.map(r => r.context.runId)).size === captures.length, 'runId');
  const evidence = new Set(captures.map(r => r.captureSha256));
  check(evidence.size === captures.length && [...evidence].every(proof), 'captures');
  const violations = captures.flatMap(r => r.violations.map(v => r.sc + '/' + v));
  const cases = live ? [...faultCases, 'loop', 'cancel', 'eof', 'unsupportedClock', 'latePad'] : faultCases;
  const extra = {};
  if (live) {
    check(context.profile === 'demand-cpu-f32-v1', 'live profile');
    extra.sustained = sustained(data.sustained, context, evidence, violations);
  }
  fields(data.faults, cases, 'faults');
  for (const name of cases) {
    const row = data.faults[name];
    const flags = ['originalAvailable', 'reasonShown', 'noLateAction', 'noAutomaticRetry'];
    if (deniedCases.includes(name) || name === 'unsupportedClock') flags.push('inferencePrevented');
    if (name === 'overload') flags.push('batchPausedFirst', 'throttledOrAborted');
    fields(row, ['deviceKey', 'traceSha256', ...flags], name);
    check(row.deviceKey === data.deviceKey && proof(row.traceSha256)
      && !evidence.has(row.traceSha256), name);
    evidence.add(row.traceSha256);
    for (const k of flags) {
      check(typeof row[k] === 'boolean', name + '/' + k);
      if (!row[k]) violations.push('SC-H10/' + name + '/' + k);
    }
  }
  return { scope: quality.scope, deviceKey: data.deviceKey, dossierSha256: digest(data),
    quality, latency, soak, performance, ...extra, violations, requiresManualReview: true, release: false };
}

// The producing workstation may differ from the cache-only player. Bind
// model identity across hosts, then bind all playback runs to the player.
function preparedPlayback(data, performance) {
  const keys = ['quality', 'pad', 'load', 'soak'];
  if (performance) keys.push('performance');
  fields(data, keys, 'prepared playback');
  const quality = reviewPrepare(data.quality);
  const pad = evaluate(data.pad, 'measurement');
  const load = evaluate(data.load, 'measurement');
  const soak = evaluate(data.soak, 'measurement');
  check(pad.sc === 'SC-H03' && load.sc === 'SC-H04'
    && soak.sc === 'SC-H07' && soak.metrics.run === 'baseline', 'prepared captures');
  const extra = performance ? evaluate(data.performance, 'measurement') : null;
  if (extra) check(extra.sc === 'SC-H07' && extra.metrics.run === 'performance', 'performance');
  const c = pad.context;
  check(c.jobs === 0 && c.runtime === 'none' && c.backend === 'none', 'offline player');
  for (const k of ['model', 'weightsSha256', 'profile']) check(c[k] === quality.context[k], k);
  return { quality, pad, load, soak, performance: extra };
}

function hardwareReview(data) {
  fields(data, ['version', 'mode', 'purpose', 'dossier', 'transport', 'physical'], 'hardware');
  const { mode, purpose, dossier, physical } = data;
  check(data.version === 1 && modes.includes(mode)
    && ['baseline', 'performance'].includes(purpose), 'scope');
  const show = purpose === 'performance';
  const offline = mode === 'prepare';
  const report = offline ? preparedPlayback(dossier, show) : reviewInference(dossier, mode);
  check(Boolean(report.performance) === show, 'performance coverage');
  const transport = evaluate(data.transport, 'measurement');
  check(transport.sc === 'SC-H02', 'transport');
  const player = report.soak.context;
  check(player.mode === mode, 'playback mode');
  const runs = [report.soak, transport, ...(offline ? [report.pad, report.load] : [report.latency])];
  if (show) runs.push(report.performance);
  for (const { context: other } of runs) {
    for (const k of Object.keys(player)) {
      if (!['runId', 'corpus'].includes(k)) check(other[k] === player[k], k);
    }
  }
  runs.push(report.quality);
  check(new Set(runs.map(r => r.context.runId)).size === runs.length, 'runId');
  const used = new Set();
  function evidence(value, name) {
    check(proof(value) && !used.has(value), name);
    used.add(value);
  }
  for (const r of runs) evidence(r.captureSha256, r.sc);
  if (!offline) {
    for (const r of Object.values(dossier.faults)) evidence(r.traceSha256, 'fault trace');
    if (mode === 'on-demand') evidence(dossier.sustained.traceSha256, 'segment trace');
  }
  const violations = offline
    ? runs.flatMap(r => r.violations.map(v => r.sc + '/' + v))
    : [...report.violations, ...transport.violations.map(v => 'SC-H02/' + v)];
  fields(physical, ['bindingSha256', 'controller', 'firmware', 'secondProfile',
    'pads', 'routing', 'switching', 'generic', 'fallback', 'playback'], 'physical');
  const binding = digest([mode, purpose, dossier, data.transport]);
  check(physical.bindingSha256 === binding, 'hardware binding');
  const identified = v => text(v) && !/^(?:none|unknown|n\/a|unbekannt|-)$/i.test(v);
  check(physical.controller === 'Denon DN-MC4000' && identified(physical.firmware)
    && identified(physical.secondProfile) && !/mc[ -]?4000/i.test(physical.secondProfile), 'controllers');
  function row(name, value, flags) {
    fields(value, ['traceSha256', ...flags], name);
    evidence(value.traceSha256, name);
    for (const flag of flags) {
      check(typeof value[flag] === 'boolean', name + '/' + flag);
      if (!value[flag]) violations.push(name + '/' + flag);
    }
  }
  // C and D add simultaneous playback load, not two extra Denon pad banks.
  fields(physical.pads, ['A', 'B'], 'pad decks');
  for (const deck of ['A', 'B']) {
    fields(physical.pads[deck], stems, 'pad roles');
    for (const stem of stems) {
      row('SC-H08/' + deck + '/' + stem, physical.pads[deck][stem],
        ['correctPad', 'mute', 'solo', 'release', 'led', 'otherDeckUnchanged']);
    }
  }
  row('SC-H08/routing', physical.routing,
    ['pflA', 'pflB', 'headphones', 'master', 'pa', 'noCueLeak', 'originalRestored']);
  row('SC-H08/switching', physical.switching,
    ['mode', 'shift', 'noHotCue', 'noSampler', 'hotplug', 'bankRestored', 'noStuckPad']);
  row('SC-H08/generic', physical.generic, ['learn', 'mute', 'solo', 'noCollision']);
  const timing = offline ? 'SC-H04' : mode === 'on-load' ? 'SC-H05' : 'SC-H06';
  row(timing + '/playback', physical.playback,
    ['playWithoutWaiting', 'originalUntilReady', 'noDropout']);
  const fallback = ['originalContinuous', 'reasonShown', 'noLateAction', 'noForcedInference'];
  if (offline) fallback.push('networkDisconnected', 'noModelStart', 'missingPackage',
    'damagedPackage', 'changedOriginal', 'overrideDenied');
  row('SC-H10/fallback', physical.fallback, fallback);
  return { mode, purpose, player, report, transport, bindingSha256: binding,
    hardwareSha256: digest(data), violations, requiresManualReview: true, release: false };
}

/** Provide a reproducible synthetic input for the demo and tests. */
export function example() {
  const rows = Array.from({ length: 30 }, (_, i) => ({
    source: 'synthetic', trial: i + 1, track: i % 2 ? 'b' : 'a',
    deckReadyMs: 100, stemReadyMs: 101 + i,
  }));
  return {
    kind: 'synthetic', sc: 'SC-H04', repetitions: 30,
    tracks: { a: 'pop', b: 'rock' }, series: { 'cache-hit': rows },
    context: {
      runId: 'fixture', build: 'test', os: 'test', arch: 'test', cpu: 'test', simd: 'none',
      cores: 1, ramMiB: 512, gpu: 'none', vramMiB: 0, driver: 'test', runtime: 'none',
      interface: 'test', sampleRate: 48000, bufferFrames: 256, decks: 2, jobs: 0,
      model: 'test', weightsSha256: 'a'.repeat(64), backend: 'none', profile: 'test',
      corpus: 'fixture', mode: 'prepare',
    },
  };
}

// Compare decimal values, allowing insignificant zeros and exponent notation.
// Never raise 10 to an exponent supplied by an unchecked JSON token.
function decimalKey(literal) {
  const [mantissa, exponent = 0] = literal.split(/[eE]/);
  const [whole, fraction = ''] = mantissa.split('.');
  const digits = (whole + fraction).replace(/^(-?)0+/, '$1');
  if (!digits || digits === '-') return '0';
  let end = digits.length;
  while (digits[end - 1] === '0') end--;
  return `${digits.slice(0, end)}e${Number(exponent) - fraction.length + (digits.length - end)}`;
}

function parseCapture(json) {
  // Every colon outside a JSON string names one property. After JSON.parse
  // a duplicate (even with Unicode escapes) has removed at least one of them.
  let properties = 0;
  const data = JSON.parse(json, (key, value, context) => {
    if (typeof value === 'number') {
      const source = context?.source;
      const parsed = String(value);
      check(typeof source === 'string' && Number.isFinite(value)
        && (source === parsed || decimalKey(source) === decimalKey(parsed)), `Präzision von ${key}`);
    }
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      properties += Object.keys(value).length;
    }
    return value;
  });
  for (const [token] of json.matchAll(/"(?:\\.|[^"\\])*"|:/g)) {
    if (token === ':') properties--;
  }
  check(properties === 0, 'doppelte JSON-Schlüssel');
  return data;
}

/** Keep CLI validation and exit codes testable without spawning a process. */
export function run(args, read = readFileSync) {
  try {
    const [flag, file, ...extra] = args;
    if (!['--fixture', '--measure', '--prepare-review', '--on-load-review', '--on-demand-review', '--hardware-review'].includes(flag) || (flag !== '--fixture' && !file) || extra.length) {
      throw new Error('node harness.mjs --fixture [datei.json] | --measure datei.json | --prepare-review datei.json | --on-load-review datei.json | --on-demand-review datei.json | --hardware-review datei.json');
    }
    const data = file ? parseCapture(read(file === '-' ? 0 : file, 'utf8')) : example();
    const report = flag === '--hardware-review' ? hardwareReview(data)
      : flag === '--prepare-review' ? reviewPrepare(data)
      : flag === '--on-load-review' ? reviewInference(data, 'on-load')
      : flag === '--on-demand-review' ? reviewInference(data, 'on-demand')
      : evaluate(data, flag === '--fixture' ? 'synthetic' : 'measurement');
    return { status: report.violations.length ? 1 : 0, stdout: JSON.stringify(report, null, 2) };
  } catch (error) {
    return { status: 2, stderr: error.message };
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const result = run(process.argv.slice(2));
  if (result.status === 2) console.error(result.stderr);
  else console.log(result.stdout);
  process.exitCode = result.status;
}
