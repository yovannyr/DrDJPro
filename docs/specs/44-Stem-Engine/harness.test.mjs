import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import { readFileSync, statSync } from 'node:fs';
import { test } from 'node:test';
import { evaluate, example, run } from './harness.mjs';

const { context } = example();
const synthetic = data => evaluate(data, 'synthetic');

function trials(values, n = 30) {
  return Array.from({ length: n }, (_, i) => ({
    source: 'synthetic', trial: i + 1, track: i % 2 ? 'b' : 'a', ...values,
  }));
}

function fixture(sc, series, mode = 'prepare') {
  return {
    kind: 'synthetic', sc, context: { ...context, mode, jobs: mode === 'prepare' ? 0 : 1, backend: 'test' },
    tracks: { a: 'pop', b: 'rock' }, repetitions: 30, series,
  };
}

function pad() {
  const values = { triggerFrame: 48000, audibleFrame: 50400 };
  return fixture('SC-H03', {
    'cache-hit/mc4000': trials(values), 'cache-hit/keyboard': trials(values),
  });
}

test('SC-H03: nearest rank, no pooling or mutation, inclusive limits and one-frame failure', () => {
  const data = pad();
  const rows = data.series['cache-hit/mc4000'];
  rows[0].audibleFrame = 52800;
  rows[1].audibleFrame = 48480;
  const before = structuredClone(data);
  const report = synthetic(data);
  assert.deepEqual(report.metrics['cache-hit/mc4000'].latencyMs, { n: 30, p95: 50, max: 100 });
  assert.equal(report.metrics['cache-hit/keyboard'].latencyMs.max, 50);
  assert.deepEqual(data, before);
  assert.deepEqual(report.violations, []);
  rows[0].audibleFrame++;
  rows[1].audibleFrame = 50401;
  assert.deepEqual(synthetic(data).violations, [
    'cache-hit/mc4000/latencyMs/p95 > 50', 'cache-hit/mc4000/latencyMs/max > 100',
  ]);
});

test('reject incomplete, duplicated, mixed, malformed or underspecified series', () => {
  for (const breakInput of [
    d => { delete d.series['cache-hit/keyboard']; },
    d => { d.series.warm = []; },
    d => { d.repetitions = 29; for (const rows of Object.values(d.series)) rows.pop(); },
    d => { d.repetitions = 31; },
    (_, rows) => rows.pop(),
    (_, rows) => { rows[14] = rows[0]; },
    (_, rows) => { delete rows[12]; },
    (_, rows) => { rows[0].source = 'loopback'; },
    (_, rows) => { rows[0].track = 'unknown'; },
    (_, rows) => { for (const r of rows) r.track = 'a'; },
    (_, rows) => { rows[0].audibleFrame = 47999; },
    (_, rows) => { rows[0].triggerFrame = 1.5; },
    (_, rows) => { rows[0].audibleFrame = NaN; },
    (_, rows) => { rows[0].triggerFrame = '100'; },
    (_, rows) => { delete rows[0].audibleFrame; },
    d => { d.tracks.b = 'POP'; },
    d => { d.context.mode = 'on-demand'; },
    d => { d.context.sampleRate = 0; },
    d => { d.context.jobs = -1; },
    d => { d.context.decks = 3; },
    d => { d.context.bufferFrames = Infinity; },
    d => { d.context.driver = '  '; },
    d => { d.context.weightsSha256 = 'invalid'; },
    d => { delete d.context.build; },
    d => { d.sc = 'SC-H99'; },
  ]) {
    const data = pad();
    breakInput(data, data.series['cache-hit/mc4000']);
    assert.throws(() => synthetic(data), /Messdaten/, String(breakInput));
  }
});

function impulse() {
  const series = {};
  for (const key of ['play', 'seek', 'loop', 'tempo', 'keylock']) {
    series[key] = trials({ vocals: 0, drums: 1, bass: 0, other: 0 });
  }
  return fixture('SC-H02', series);
}

test('SC-H02: signed offsets include all four stems, the reference and every transport case', () => {
  const data = impulse();
  const { series } = data;
  assert.deepEqual(synthetic(data).violations, []);
  series.seek[0].vocals = -1;
  assert.equal(synthetic(data).metrics.seek.driftSamples.max, 2);
  assert.deepEqual(synthetic(data).violations, ['seek/driftSamples/max > 1']);
  delete series.keylock;
  assert.throws(() => synthetic(data), /series/);
});

test('SC-H04: measure only additional time and allow more than thirty trials', () => {
  const rows = trials({ deckReadyMs: 150, stemReadyMs: 90 }, 40);
  const data = fixture('SC-H04', { 'cache-hit': rows });
  data.repetitions = rows.length;
  rows[0].stemReadyMs = rows[1].stemReadyMs = 410;
  assert.deepEqual(synthetic(data).metrics['cache-hit'].extraMs, { n: 40, p95: 0, max: 260 });
  rows[2].stemReadyMs = 401;
  assert.deepEqual(synthetic(data).violations, ['cache-hit/extraMs/p95 > 250']);
});

test('SC-H04: decimal p95 at 250 ms passes, a real excess fails', () => {
  const rows = trials({ deckReadyMs: 100.1, stemReadyMs: 350.1 });
  const data = fixture('SC-H04', { 'cache-hit': rows });
  const report = synthetic(data);
  assert.deepEqual(report.violations, []);
  assert.equal(report.metrics['cache-hit'].extraMs.p95, 250);
  // Binary subtraction would hide this excess by returning exactly 250.
  for (const row of rows.slice(0, 2)) {
    row.deckReadyMs = 0.09999999999999;
    row.stemReadyMs = 250.1;
  }
  assert.deepEqual(synthetic(data).violations, ['cache-hit/extraMs/p95 > 250']);
});

test('SC-H05: cold and warm are separate, full-track time cannot replace first window', () => {
  const warm = trials({ durationMs: 240000, windowMs: 2000, completeMs: 60000 });
  const cold = trials({ durationMs: 240000, windowMs: 5000, completeMs: 80000 });
  const data = fixture('SC-H05', { cold, warm }, 'on-load');
  assert.equal(synthetic(data).metrics.cold.windowMs.p95, 5000);
  assert.deepEqual(synthetic(data).violations, []);
  warm[0].completeMs++;
  assert.deepEqual(synthetic(data).violations, ['warm/completeMs/max > 60000']);
  warm[0].completeMs = 100;
  assert.throws(() => synthetic(data), /on-load/);
  delete data.series.cold;
  assert.throws(() => synthetic(data), /series/);
});

test('SC-H06: no cache substitute, missing load or invalid RTF denominator', () => {
  const warm = trials({ triggerFrame: 100, audibleFrame: 48100, processingMs: 800, audioMs: 1000 });
  const data = fixture('SC-H06', { cold: structuredClone(warm), warm }, 'on-demand');
  warm[0].audibleFrame = 96100;
  assert.deepEqual(synthetic(data).violations, []);
  warm[0].processingMs++;
  warm[0].audibleFrame++;
  assert.deepEqual(synthetic(data).violations, ['warm/latencyMs/max > 2000', 'warm/rtf/max > 0.8']);
  warm[0].audioMs = 0;
  assert.throws(() => synthetic(data), /RTF/);
  warm[0].audioMs = 1000;
  data.context.jobs = 0;
  assert.throws(() => synthetic(data), /jobs/);
  data.context.jobs = 1;
  data.series = { 'cache-hit': warm };
  assert.throws(() => synthetic(data), /series/);
});

test('SC-H06: decimal RTF at 0.8 passes, one slower segment fails', () => {
  const warm = trials({ triggerFrame: 0, audibleFrame: 1, processingMs: 161.36, audioMs: 201.7 });
  const data = fixture('SC-H06', { cold: structuredClone(warm), warm }, 'on-demand');
  const report = synthetic(data);
  assert.deepEqual(report.violations, []);
  assert.equal(report.metrics.warm.rtf.max, 0.8);
  // Binary division would hide this excess by returning exactly 0.8.
  warm[0].processingMs = 80.16000000000001;
  warm[0].audioMs = 100.2;
  assert.deepEqual(synthetic(data).violations, ['warm/rtf/max > 0.8']);
});

function corpus() {
  const tracks = {}, reference = {};
  for (const type of ['merengue', 'bachata', 'salsa', 'reggaeton', 'pop', 'rock']) {
    for (const id of [type + '1', type + '2']) {
      tracks[id] = type;
      reference[id] = { source: 'synthetic' };
      for (const k of ['vocals', 'drums', 'bass', 'other']) {
        reference[id][k] = { estimateDb: 0, mixDb: -3 };
      }
    }
  }
  return { kind: 'synthetic', sc: 'SC-H11', context, tracks, series: { reference } };
}

test('SC-H11: enforce paired median gain, absolute floor and improved fraction per stem', () => {
  const data = corpus();
  const rows = Object.values(data.series.reference);
  for (const r of rows.slice(0, 3)) r.drums.mixDb = 0;
  assert.deepEqual(synthetic(data).violations, []);
  rows[3].drums.mixDb = 0;
  for (const r of rows) {
    r.vocals = { estimateDb: -1, mixDb: -5 };
    r.bass.mixDb = -2.99;
  }
  assert.deepEqual(synthetic(data).violations, ['vocals', 'drums', 'bass']);
  delete rows[0].other;
  assert.throws(() => synthetic(data), /quality/);
});

test('SC-H11: decimal gain at 3 dB passes, a smaller paired median fails', () => {
  const data = corpus();
  const rows = Object.values(data.series.reference);
  for (const row of rows) row.bass = { estimateDb: 4.1, mixDb: 1.1 };
  const report = synthetic(data);
  assert.deepEqual(report.violations, []);
  assert.equal(report.metrics.bass.medianGainDb, 3);
  for (const row of rows.slice(0, 6)) row.bass.mixDb = 1.1000000000000003;
  assert.deepEqual(synthetic(data).violations, ['bass']);
});

test('SC-H11: no missing genre, track or non-finite score', () => {
  const data = corpus();
  data.series.reference.rock1.other.mixDb = -Infinity;
  assert.throws(() => synthetic(data), /other/);
  delete data.series.reference.rock1;
  assert.throws(() => synthetic(data), /track coverage/);
  delete data.tracks.rock1;
  assert.throws(() => synthetic(data), /corpus/);
});

test('measurement schema requires a raw capture and physical source for every pad trial', () => {
  const data = pad();
  assert.throws(() => evaluate(data, 'measurement'), /kind/);
  data.kind = 'measurement';
  assert.throws(() => evaluate(data, 'measurement'), /document/);
  data.captureSha256 = 'b'.repeat(64);
  assert.throws(() => evaluate(data, 'measurement'), /fixture/);
  Object.assign(data.context, { runId: 'schema-test', corpus: 'schema-test' });
  assert.throws(() => evaluate(data, 'measurement'), /source/);
  for (const row of Object.values(data.series).flat()) row.source = 'loopback';
  // In-memory schema test only. Even a well-formed submission cannot grant approval.
  assert.equal(evaluate(data, 'measurement').release, false);
  assert.throws(() => synthetic(data), /kind/);
  data.series['cache-hit/keyboard'][29].source = 'ui';
  assert.throws(() => evaluate(data, 'measurement'), /source/);
});

for (const [data, source] of [
  [impulse(), 'impulse'], [pad(), 'loopback'], [example(), 'monotonic'], [corpus(), 'reference'],
]) {
  test(`${data.sc}: Prepare measurements require the package model even without a runtime`, () => {
    data.kind = 'measurement';
    data.captureSha256 = 'b'.repeat(64);
    data.context = { ...data.context, runId: 'schema-test', corpus: 'schema-test',
      model: 'model-v1', runtime: 'none', backend: 'none' };
    for (const group of Object.values(data.series)) {
      for (const row of Object.values(group)) row.source = source;
    }
    const measure = () => run(['--measure', '-'], () => JSON.stringify(data));
    assert.equal(measure().status, 0);
    for (const model of ['none', 'NoNe']) {
      data.context.model = model;
      const result = measure();
      assert.equal(result.status, 2);
      assert.match(result.stderr, /model/);
      assert.equal(result.stdout, undefined);
    }
  });
}

function inferenceCapture(sc) {
  const onLoad = sc === 'SC-H05';
  const values = onLoad
    ? { source: 'monotonic', durationMs: 240000, windowMs: 2000, completeMs: 60000 }
    : { source: 'loopback', playing: true, triggerFrame: 0, audibleFrame: 100, processingMs: 8, audioMs: 10 };
  const warm = trials({ ...values, modelLoaded: true, cacheHit: false });
  const cold = warm.map(row => ({ ...row, modelLoaded: false }));
  const data = fixture(sc, { cold, warm }, onLoad ? 'on-load' : 'on-demand');
  Object.assign(data, { kind: 'measurement', captureSha256: 'b'.repeat(64) });
  Object.assign(data.context, { runId: 'schema-test', corpus: 'schema-test',
    model: 'model-v1', runtime: 'runtime-v1', backend: 'CPU' });
  return data;
}

test('SC-H05/H06: warm inference requires a model, runtime and backend', () => {
  for (const sc of ['SC-H05', 'SC-H06']) {
    const data = inferenceCapture(sc);
    const measure = () => run(['--measure', '-'], () => JSON.stringify(data));
    assert.equal(measure().status, 0, sc);
    for (const field of ['model', 'runtime', 'backend']) {
      const original = data.context[field];
      for (const value of ['none', 'NONE', '', undefined]) {
        data.context[field] = value;
        const result = measure();
        assert.equal(result.status, 2, `${sc} / ${field} = ${value}`);
        assert.equal(result.stdout, undefined);
      }
      data.context[field] = original;
    }
    Object.assign(data.context, { model: 'none', runtime: 'none' });
    assert.equal(measure().status, 2, sc);
  }
});

test('reject cache hits, wrong model state and paused decks in a live capture', () => {
  const data = inferenceCapture('SC-H06');
  const { cold, warm } = data.series;
  const validate = () => evaluate(data, 'measurement');
  assert.equal(validate().release, false);
  cold[0].modelLoaded = true;
  assert.throws(validate, /cold/);
  cold[0].modelLoaded = false;
  warm[15].cacheHit = true;
  assert.throws(validate, /warm/);
  warm[15].cacheHit = false;
  warm[15].playing = false;
  assert.throws(validate, /playing/);
});

test('CLI is reproducible and never emits a partial report on bad input', () => {
  const demo = JSON.parse(run(['--fixture']).stdout);
  assert.equal(demo.kind, 'synthetic');
  assert.deepEqual(demo.metrics['cache-hit'].extraMs, { n: 30, p95: 29, max: 30 });
  assert.equal(run(['--measure']).status, 2);
  const data = pad();
  const cli = flag => run([flag, '-'], () => JSON.stringify(data));
  const ok = cli('--fixture');
  assert.equal(ok.status, 0, ok.stderr);
  assert.deepEqual(JSON.parse(ok.stdout), synthetic(data));
  assert.equal(cli('--fixture').stdout, ok.stdout);
  assert.equal(cli('--measure').status, 2);
  assert.equal(cli('--unknown').status, 2);
  assert.equal(run(['--fixture', '-'], () => '{').status, 2);
  data.series['cache-hit/mc4000'][0].audibleFrame *= 2;
  assert.equal(cli('--fixture').status, 1);
  data.series['cache-hit/mc4000'].pop();
  const invalid = cli('--fixture');
  assert.equal(invalid.status, 2);
  assert.equal(invalid.stdout, undefined);
});

test('CLI checks raw decimals before SC-H04 subtraction and accepts equivalent spellings', () => {
  const data = example();
  Object.assign(data, { kind: 'measurement', captureSha256: 'b'.repeat(64) });
  Object.assign(data.context, { runId: 'schema-test', corpus: 'schema-test' });
  for (const row of data.series['cache-hit']) Object.assign(row, { source: 'monotonic', stemReadyMs: 350 });
  const input = JSON.stringify(data);
  const measure = literal => run(['--measure', '-'], () =>
    input.replaceAll('"stemReadyMs":350', `"stemReadyMs":${literal}`));
  for (const literal of ['350', '350.00000000000000', '3.500E+2', '35000e-2']) {
    const result = measure(literal);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(JSON.parse(result.stdout).metrics['cache-hit'].extraMs.p95, 250);
  }
  assert.equal(measure('350.00000000000006').status, 1);
  for (const literal of ['350.00000000000001', '3.5000000000000001e2']) {
    const result = measure(literal);
    assert.equal(result.status, 2, literal);
    assert.match(result.stderr, /Präzision/);
    assert.equal(result.stdout, undefined);
  }
});

test('CLI rejects precision loss in other metrics and integer fields', () => {
  for (const [data, original, rounded] of [
    [inferenceCapture('SC-H05'), '"windowMs":2000', '"windowMs":2000.00000000000001'],
    [inferenceCapture('SC-H06'), '"processingMs":8', '"processingMs":8.0000000000000001'],
    [corpus(), '"mixDb":-3', '"mixDb":-2.99999999999999999'],
    [example(), '"jobs":0', '"jobs":1e-9999'],
    [example(), '"repetitions":30', '"repetitions":30.0000000000000001'],
  ]) {
    const flag = data.kind === 'measurement' ? '--measure' : '--fixture';
    const json = JSON.stringify(data);
    assert.equal(run([flag, '-'], () => json).status, 0);
    const result = run([flag, '-'], () => json.replaceAll(original, rounded));
    assert.equal(result.status, 2, rounded);
    assert.match(result.stderr, /Präzision/);
  }
});

test('CLI rejects duplicate keys in each object, including escaped names and trial rows', () => {
  const data = example();
  Object.assign(data, { kind: 'measurement', captureSha256: 'b'.repeat(64) });
  Object.assign(data.context, { runId: 'schema-test', corpus: 'schema-test', build: '{"kind":"synthetic"}' });
  for (const row of data.series['cache-hit']) row.source = 'monotonic';
  const input = JSON.stringify(data);
  const measure = json => run(['--measure', '-'], () => json);
  assert.equal(measure(input).status, 0);
  for (const json of [
    input.replace('"kind"', '"kind":"synthetic","kind"'),
    input.replace('"source"', '"source":"synthetic","source"'),
    input.replace('"source"', '"so\\u0075rce":"synthetic","source"'),
    input.replace('"runId"', '"runId":"fixture","runId"'),
    input.replace('"a":"pop"', '"a":"pop","a":"pop"'),
  ]) {
    const invalid = measure(json);
    assert.equal(invalid.status, 2);
    assert.match(invalid.stderr, /doppelte JSON-Schlüssel/);
    assert.equal(invalid.stdout, undefined);
  }
  const duplicate = JSON.stringify(example()).replace('"kind"', '"kind":"measurement","kind"');
  assert.equal(run(['--fixture', '-'], () => duplicate).status, 2);
});

const tasks = JSON.parse(readFileSync(new URL('./tasks.json', import.meta.url), 'utf8'));

test('H1-01 separately checks the import analysis trigger with only stem models configured', () => {
  const task = tasks.find(t => t.id === 'H1-01');
  assert.ok(task.paths.includes('src/library.rs'));
  const trigger = task.acceptance.find(s => s.includes('library::analyze_import_metadata'));
  assert.match(trigger, /DRDJ_STEM_MODELS/);
  assert.match(trigger, /0 Aufrufe von AudioAnalyzer::analyze_cancellable/);
  assert.ok(task.tests.some(cmd => cmd.includes('--features ml-import')
    && cmd.includes('library::tests::stem_models_alone_do_not_trigger_import_analysis')));
});

test('task queue is ordered, points to real files and covers the SC of each gate', () => {
  const root = new URL('../../../', import.meta.url);
  const coverage = [null, [1, 2, 9, 11, 12, 13], [3, 4, 7, 8], [5, 7, 10, 11], [6, 7, 10, 11],
    Array.from({ length: 14 }, (_, i) => i + 1)];
  let index = 0;
  for (let gate = 1; gate <= 5; gate++) {
    const ids = new Set();
    let number = 0;
    while (tasks[index]?.id.startsWith(`H${gate}-`)) {
      const t = tasks[index++];
      assert.equal(t.id, `H${gate}-${String(++number).padStart(2, '0')}`);
      assert.deepEqual(Object.keys(t).sort(), ['acceptance', 'id', 'objective', 'paths', 'tests']);
      assert.ok(t.objective.trim());
      for (const list of [t.paths, t.acceptance, t.tests]) {
        assert.ok(Array.isArray(list) && list.length && list.every(s => s.trim()), t.id);
      }
      for (const path of t.paths) {
        assert.match(path, /^(?!.*\.\.)[\w.-]+(?:\/[\w.-]+)*$/);
        assert.ok(statSync(new URL(path, root)).isFile(), path);
      }
      const criteria = t.acceptance.join(' ').match(/SC-H\d+/g);
      assert.ok(criteria, t.id);
      for (const id of criteria) {
        assert.match(id, /^SC-H(0[1-9]|1[0-4])$/);
        ids.add(Number(id.slice(-2)));
      }
    }
    assert.ok(number > 1);
    for (const id of coverage[gate]) assert.ok(ids.has(id), `H${gate} / SC-H${id}`);
  }
  assert.equal(index, tasks.length);
});

// Structural test data only. No recordings or attestations are produced.
const fingerprint = value => createHash('sha256').update(JSON.stringify(value)).digest('hex');
function dossier() {
  const measurement = corpus();
  measurement.kind = 'measurement';
  measurement.captureSha256 = fingerprint('test raw');
  measurement.context = { ...context, runId: 'test-run', corpus: 'test-corpus',
    backend: 'cpu-test', runtime: 'test-runtime', jobs: 1 };
  for (const row of Object.values(measurement.series.reference)) row.source = 'reference';
  const review = key => ({ reviewer: 'test', date: '2026-01-01', scope: 'local-prepare',
    evidenceSha256: fingerprint(key), allowed: true });
  const panel = ['p1', 'p2', 'p3'];
  const map = (keys, fn) => Object.fromEntries(keys.map(k => [k, fn(k)]));
  const stems = ['vocals', 'drums', 'bass', 'other'];
  const recordings = map(Object.keys(measurement.tracks), id => ({
    rights: review(id), genre: measurement.tracks[id], mixSha256: fingerprint(id + 'mix'),
    references: map(stems, stem => fingerprint(id + stem)),
    listening: map(panel, p => ({
      blind: true, randomized: true, unclipped: true, gainOnly: true, notesSha256: fingerprint(id + p),
      roles: map(stems, () => ({ frame: 0, soloLU: -0.2, mutedLU: 0.2 })),
      scores: { bleed: 3, transients: 3, bass: 3, groove: 3, vocals: 3, boundaries: 3 },
      verdict: 'usable', recheckSha256: null,
    })),
  }));
  return { version: 1, measurement, evidence: { measurementSha256: fingerprint(measurement),
    components: map(['weights', 'runtime', 'decoder', 'application'], review),
    panel, seedSha256: fingerprint('seed'), keySha256: fingerprint('key'),
    protocolSha256: fingerprint('protocol'), recordings } };
}

const checkDossier = data => run(['--prepare-review', '-'], () => JSON.stringify(data));

test('Prepare: only a complete profile-bound index reaches manual review', () => {
  const data = dossier();
  const result = checkDossier(data);
  assert.equal(result.status, 0, result.stderr);
  const report = JSON.parse(result.stdout);
  assert.equal(report.release, false);
  assert.equal(report.requiresManualReview, true);
  assert.equal(report.evidenceSha256, fingerprint(data.evidence));
  assert.equal(report.metrics.drums.n, 12);
  assert.equal(run(['--prepare-review']).status, 2);
  assert.equal(checkDossier({ ...data, measurement: corpus() }).status, 2);
  for (const name of ['profile', 'build', 'model', 'corpus', 'runtime', 'weightsSha256']) {
    const changed = structuredClone(data);
    changed.measurement.context[name] = fingerprint('changed');
    assert.match(checkDossier(changed).stderr, /measurementSha256/);
  }
  data.measurement.context.mode = 'on-load';
  data.evidence.measurementSha256 = fingerprint(data.measurement);
  assert.equal(checkDossier(data).status, 2);
});

test('Prepare: reject incomplete evidence, repeated audio and missing or duplicate listeners', () => {
  for (const mutate of [
    e => delete e.components.weights,
    e => { e.components.decoder.scope = 'other'; },
    e => { e.components.application.date = '2026-02-29'; },
    e => delete e.recordings.pop1.rights,
    e => delete e.recordings.rock1.references.other,
    e => { e.recordings.rock1.mixSha256 = e.recordings.pop1.mixSha256; },
    e => { e.panel[1] = 'p1'; },
    e => delete e.recordings.salsa2.listening.p1,
    e => delete e.recordings.pop1.listening.p1.roles.bass.mutedLU,
    e => { e.recordings.rock1.listening.p1.scores.bleed = 3.5; },
    e => { e.seedSha256 = e.keySha256; },
  ]) {
    const data = dossier();
    mutate(data.evidence);
    const result = checkDossier(data);
    assert.equal(result.status, 2, String(mutate));
    assert.equal(result.stdout, undefined);
  }
});

test('Prepare: objective, license, loudness, blinding, median and veto failures are cumulative', () => {
  const data = dossier();
  for (const r of Object.values(data.measurement.series.reference)) r.vocals.estimateDb = -1;
  data.evidence.measurementSha256 = fingerprint(data.measurement);
  data.evidence.components.runtime.allowed = false;
  data.evidence.recordings.pop1.rights.allowed = false;
  const { p1, p2, p3 } = data.evidence.recordings.pop1.listening;
  p1.scores.groove = 1;
  p2.scores.groove = 2;
  p2.verdict = 'open';
  p3.roles.other.soloLU = -0.20001;
  p3.blind = false;
  const result = checkDossier(data);
  assert.equal(result.status, 1, result.stderr);
  assert.deepEqual(JSON.parse(result.stdout).violations, [
    'vocals', 'rights/runtime', 'rights/track/pop1', 'listening/pop1/p1/veto',
    'listening/pop1/p2/veto', 'listening/pop1/p3/blind', 'listening/pop1/p3/other/soloLU',
    'listening/pop1/groove',
  ]);
});

test('Prepare: a single 1 requires a documented countercheck and resolved verdict', () => {
  const data = dossier();
  const row = data.evidence.recordings.pop2.listening.p1;
  row.scores.boundaries = 1;
  assert.equal(checkDossier(data).status, 1);
  row.recheckSha256 = fingerprint('countercheck');
  row.verdict = 'unusable';
  assert.equal(checkDossier(data).status, 1);
  row.verdict = 'usable';
  assert.equal(checkDossier(data).status, 0);
});

test('Prepare: reject repeated four-track recordings regardless of role order', () => {
  const data = dossier();
  const { pop1, pop2 } = data.evidence.recordings;
  pop2.references.bass = pop1.references.bass;
  assert.equal(checkDossier(data).status, 0);
  pop2.references = { ...pop1.references };
  assert.match(checkDossier(data).stderr, /duplicate reference recording/);
  pop2.references.drums = pop1.references.other;
  pop2.references.other = pop1.references.drums;
  assert.match(checkDossier(data).stderr, /duplicate reference recording/);
});

function soak(performance = false) {
  const { tracks, context } = example();
  const n = performance ? 240 : 60;
  const callbacks = n * 60 * context.sampleRate / context.bufferFrames;
  const minutes = Array.from({ length: n }, (_, i) => ({
    source: 'synthetic', firstFrame: i * 2880000, playingFrames: 2880000,
    decks: i % 2 ? ['b', 'a'] : ['a', 'b'],
    cpuPercent: 43.5, ramMiB: 200, vramMiB: 0,
    pads: 4, seeks: 2, loops: 1, backgroundJobs: 1,
    underruns: 0, dropouts: 0, clipping: 0, wrongDeck: 0,
  }));
  return { kind: 'synthetic', sc: 'SC-H07', context, tracks,
    series: { run: performance ? 'performance' : 'baseline', minutes,
      callbackNs: [[1000000, callbacks * 0.95], [5333333, callbacks * 0.05]] } };
}

test('SC-H07: separate 2/4 deck duration, weighted rank and exact deadline', () => {
  for (const performance of [false, true]) {
    const data = soak(performance);
    if (performance) {
      data.context.decks = 4;
      for (const row of data.series.minutes) row.decks.push('a', 'b');
    }
    const { metrics, violations, release } = synthetic(data);
    assert.deepEqual(violations, []);
    assert.equal(release, false);
    assert.equal(metrics.minutes, performance ? 240 : 60);
    assert.equal(metrics.callbackNs.p95, 1000000);
    assert.equal(metrics.callbackNs.max, 5333333);
    const [fast, slow] = data.series.callbackNs;
    fast[1]--;
    slow[1]++;
    slow[0]++;
    const report = synthetic(data);
    assert.equal(report.metrics.callbackNs.p95, 5333334);
    assert.equal(report.metrics.callbackNs.misses, slow[1]);
    assert.deepEqual(report.violations, ['deadline']);
  }
});

test('SC-H07: no missing minute, deck, frame, callback, trace or job evidence', () => {
  for (const damage of [
    d => { d.series.run = 'performance'; },
    d => { d.series.minutes.pop(); },
    d => { d.context.decks = 4; },
    d => { d.series.minutes[20].firstFrame--; },
    d => { d.series.minutes[4].playingFrames--; },
    d => { d.series.minutes[4].decks[0] = 'x'; },
    d => { d.series.minutes[3].source = 'playback'; },
    d => { d.series.minutes[2].ramMiB = 0; },
    d => { d.series.minutes[2].vramMiB = 1; },
    d => { delete d.series.minutes[1].backgroundJobs; },
    d => { d.series.callbackNs[0][1]--; },
    d => { d.series.callbackNs.reverse(); },
    d => { d.series.callbackNs[0][0] = 2.5; },
    d => { d.series.callbackNs[0][0] = 5333333; },
  ]) {
    const data = soak();
    damage(data);
    assert.throws(() => synthetic(data));
  }
});

test('SC-H07: CLI separates sources and flags single faults and missing repeated activity', () => {
  const d = soak();
  const measure = () => run(['--measure', '-'], () => JSON.stringify(d));
  assert.equal(measure().status, 2);
  Object.assign(d, { kind: 'measurement', captureSha256: '0'.repeat(64) });
  Object.assign(d.context, { runId: 'test-run', corpus: 'test-corpus' });
  for (const row of d.series.minutes) row.source = 'playback';
  assert.equal(measure().status, 2);
  d.captureSha256 = 'f'.repeat(64);
  assert.equal(measure().status, 0);
  assert.equal(JSON.parse(measure().stdout).release, false);
  for (const row of d.series.minutes.slice(1)) {
    Object.assign(row, { pads: 0, loops: 0, seeks: 0, backgroundJobs: 0, decks: ['a', 'b'] });
  }
  Object.assign(d.series.minutes[59], { underruns: 1, dropouts: 1, clipping: 1, wrongDeck: 1 });
  const result = measure();
  assert.equal(result.status, 1);
  assert.equal(JSON.parse(result.stdout).violations.length, 9);
});

test('SC-H07: include paused deck changes in elapsed coverage but exclude them from playing time', () => {
  const d = soak();
  const { minutes, callbackNs } = d.series;
  minutes[8].playingFrames -= 1440000;
  minutes[21].playingFrames -= 1440000;
  assert.throws(() => synthetic(d), /playing time/);
  minutes.push({ ...minutes[0], firstFrame: 60 * 2880000 });
  assert.throws(() => synthetic(d), /callback coverage/);
  callbackNs[0][1] += 11250;
  assert.equal(synthetic(d).metrics.playingFrames, 60 * 2880000);
  minutes[8].playingFrames--;
  assert.throws(() => synthetic(d), /playing time/);
  minutes[8].playingFrames++;
  minutes[8].dropouts++;
  assert.deepEqual(synthetic(d).violations, ['minute/9/dropouts']);
});

test('SC-H07: count last partial callback at 44100 Hz without rounding the deadline up', () => {
  const d = soak();
  Object.assign(d.context, { sampleRate: 44100, bufferFrames: 512 });
  d.series.minutes.forEach((row, i) => {
    row.firstFrame = 2646000 * i;
    row.playingFrames = 2646000;
  });
  d.series.callbackNs = [[11609977, 310079]];
  assert.deepEqual(synthetic(d).violations, []);
  d.series.callbackNs[0][0]++;
  assert.equal(synthetic(d).metrics.callbackNs.misses, 310079);
});

test('SC-H07: idle-only activity cannot qualify or hide audio errors', () => {
  const d = soak();
  const { minutes, callbackNs } = d.series;
  for (const row of minutes) {
    Object.assign(row, { pads: 0, loops: 0, seeks: 0, backgroundJobs: 0, decks: ['a', 'b'] });
  }
  const idle = soak().series.minutes.slice(0, 3);
  idle[1].wrongDeck++;
  minutes.unshift(...idle);
  for (const [i, row] of minutes.entries()) {
    row.firstFrame = i * 2880000;
    if (i < 3) row.playingFrames = 0;
  }
  callbackNs[0][1] += 3 * 11250;
  assert.deepEqual(synthetic(d).violations, ['minute/2/wrongDeck', 'activity/pads',
    'activity/loops', 'activity/seeks', 'activity/backgroundJobs', 'activity/changes']);
});

// Schema fixtures only. No native captures, listening or rights assertions.
function onLoadReview() {
  const quality = dossier();
  const c = quality.measurement.context;
  c.mode = 'on-load';
  c.deviceKey = fingerprint('test key');
  quality.evidence.measurementSha256 = fingerprint(quality.measurement);
  for (const item of Object.values(quality.evidence.components)) item.scope = 'local-on-load';
  for (const item of Object.values(quality.evidence.recordings)) item.rights.scope = 'local-on-load';
  const latency = inferenceCapture('SC-H05');
  latency.context = { ...c, runId: 'timing-test', corpus: 'timing-corpus' };
  const burn = soak();
  Object.assign(burn, { kind: 'measurement', captureSha256: fingerprint('test soak'),
    context: { ...c, runId: 'soak-test', corpus: 'soak-corpus' } });
  for (const row of burn.series.minutes) row.source = 'playback';
  const deviceKey = fingerprint('test key');
  const denied = ['negativeProbe', 'missingBackend', 'missingModel', 'failedBenchmark', 'overrideAttempt'];
  const faults = Object.fromEntries([...denied, 'outOfMemory', 'workerFailure', 'suspend', 'deviceChange',
    'underrun', 'modeChange', 'overload', 'seek', 'unload'].map(name => [name, {
    deviceKey, traceSha256: fingerprint(name), originalAvailable: true, reasonShown: true,
    noLateAction: true, noAutomaticRetry: true,
  }]));
  for (const name of denied) faults[name].inferencePrevented = true;
  faults.overload.batchPausedFirst = true;
  faults.overload.throttledOrAborted = true;
  return { version: 1, deviceKey, quality, latency, soak: burn, faults };
}

const checkOnLoad = data => run(['--on-load-review', '-'], () => JSON.stringify(data));

test('On Load: separate quality, timing, soak and fault index never grants a release', () => {
  const data = onLoadReview();
  const result = checkOnLoad(data);
  assert.equal(result.status, 0, result.stderr || result.stdout);
  const report = JSON.parse(result.stdout);
  assert.equal(report.scope, 'local-on-load');
  assert.equal(report.release, false);
  assert.equal(report.requiresManualReview, true);
  assert.equal(report.dossierSha256, fingerprint(data));
  assert.equal(checkDossier(data.quality).status, 2);
  assert.equal(checkOnLoad({ ...data, quality: dossier() }).status, 2);
  assert.equal(run(['--on-load-review']).status, 2);
});

test('On Load: reject changed devices, modes, workloads, scope or shared evidence', () => {
  for (const mutate of [
    d => { d.latency.context.bufferFrames *= 2; },
    d => { delete d.soak.context.deviceKey; },
    d => { d.latency.context.deviceKey = fingerprint('other'); },
    d => { d.soak.context.driver += '-new'; },
    d => { d.soak.context.mode = 'on-demand'; },
    d => { d.latency.context.weightsSha256 = fingerprint('other'); },
    d => { d.latency.context.jobs++; },
    d => { d.latency.context.runId = d.soak.context.runId; },
    d => { d.latency.captureSha256 = d.soak.captureSha256; },
    d => { d.faults.underrun.traceSha256 = d.faults.deviceChange.traceSha256; },
    d => { d.faults.workerFailure.deviceKey = fingerprint('other'); },
    d => { delete d.faults.suspend; },
    d => { d.quality.evidence.components.weights.scope = 'local-prepare'; },
    d => { d.quality.evidence.recordings[Object.keys(d.quality.evidence.recordings)[0]].rights.scope = 'local-on-demand'; },
    d => { d.latency.series.warm[0].cacheHit = true; },
    d => { d.latency.series.cold[0].modelLoaded = true; },
  ]) {
    const data = onLoadReview();
    mutate(data);
    assert.equal(checkOnLoad(data).status, 2, String(mutate));
  }
});

test('On Load: cold results stay separate and each failed criterion remains visible', () => {
  const data = onLoadReview();
  for (const row of data.latency.series.cold) {
    row.windowMs = 10000;
    row.completeMs = 120000;
  }
  assert.equal(checkOnLoad(data).status, 0);
  data.latency.series.warm[0].completeMs++;
  data.latency.series.warm[0].windowMs++;
  data.latency.series.warm[1].windowMs++;
  data.soak.series.minutes[3].dropouts = 1;
  data.quality.evidence.components.runtime.allowed = false;
  data.faults.seek.noLateAction = false;
  data.faults.overload.batchPausedFirst = false;
  const result = checkOnLoad(data);
  assert.equal(result.status, 1, result.stderr);
  const { violations } = JSON.parse(result.stdout);
  for (const sc of ['SC-H11', 'SC-H05', 'SC-H07', 'SC-H10']) {
    assert.ok(violations.some(v => v.startsWith(sc + '/')));
  }
  assert.equal(violations.length, 6);
});

test('On Load: missing proof, forced inference and continued overload each block review', () => {
  for (const name of ['negativeProbe', 'missingBackend', 'missingModel', 'failedBenchmark',
    'overrideAttempt', 'overload']) {
    const data = onLoadReview();
    const flag = name === 'overload' ? 'throttledOrAborted' : 'inferencePrevented';
    data.faults[name][flag] = false;
    const result = checkOnLoad(data);
    assert.equal(result.status, 1);
    assert.deepEqual(JSON.parse(result.stdout).violations, ['SC-H10/' + name + '/' + flag]);
    delete data.faults[name][flag];
    assert.equal(checkOnLoad(data).status, 2);
    delete data.faults[name];
    assert.equal(checkOnLoad(data).status, 2);
  }
});

test('On Load: a performance trace supplements a separate baseline on the same setup', () => {
  const d = onLoadReview();
  const performance = soak(true);
  performance.context = { ...d.soak.context, runId: 'test-performance' };
  performance.captureSha256 = fingerprint('test performance');
  performance.kind = 'measurement';
  for (const row of performance.series.minutes) row.source = 'playback';
  assert.equal(checkOnLoad({ ...d, soak: performance }).status, 2);
  assert.equal(checkOnLoad({ ...d, performance: d.soak }).status, 2);
  const review = () => checkOnLoad({ ...d, performance });
  const result = review();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(JSON.parse(result.stdout).performance.metrics.run, 'performance');
  performance.series.minutes[86].underruns = 1;
  assert.equal(review().status, 1);
  performance.captureSha256 = d.soak.captureSha256;
  assert.equal(review().status, 2);
  performance.captureSha256 = fingerprint('test performance');
  performance.context.driver += '-new';
  assert.equal(review().status, 2);
});

// Synthetic schema exercises only. These values never authorize a device.
function demandReview() {
  const data = onLoadReview();
  const c = data.quality.measurement.context;
  c.mode = 'on-demand';
  c.profile = 'demand-cpu-f32-v1';
  data.quality.evidence.measurementSha256 = fingerprint(data.quality.measurement);
  for (const item of Object.values(data.quality.evidence.components)) item.scope = 'local-on-demand';
  for (const item of Object.values(data.quality.evidence.recordings)) item.rights.scope = 'local-on-demand';
  data.latency = inferenceCapture('SC-H06');
  data.latency.context = { ...c, runId: 'live-latency', corpus: 'live-test' };
  data.soak.context = { ...c, runId: 'live-soak', corpus: 'soak-test' };
  for (const name of ['loop', 'cancel', 'eof', 'latePad', 'unsupportedClock']) {
    data.faults[name] = { ...data.faults.seek, traceSha256: fingerprint(name) };
  }
  data.faults.unsupportedClock.inferencePrevented = true;
  const frames = 108 * 4096;
  data.sustained = { deviceKey: c.deviceKey, decks: c.decks, channels: 2, rate: 44100,
    traceSha256: fingerprint('live-rtf'), segments: Array.from({ length: 30 }, (_, i) => ({
      startFrame: i * frames, frames, processingNs: Math.floor(frames * 800000000 / 44100),
      playing: true, cacheHit: false, modelLoaded: true, includesDecode: true,
      includesHandoff: true, synchronous: true,
    })) };
  return data;
}

const checkDemand = data => run(['--on-demand-review', '-'], () => JSON.stringify(data));

test('On Demand: separate live quality, latency, sustained RTF and soak never enable a device', () => {
  const data = demandReview();
  const result = checkDemand(data);
  assert.equal(result.status, 0, result.stderr || result.stdout);
  const report = JSON.parse(result.stdout);
  assert.equal(report.scope, 'local-on-demand');
  assert.equal(report.release, false);
  assert.equal(report.requiresManualReview, true);
  assert.equal(report.sustained.rtf.n, 30);
  assert.equal(report.dossierSha256, fingerprint(data));
  assert.equal(checkDemand(onLoadReview()).status, 2);
  assert.equal(checkOnLoad(data).status, 2);
  assert.equal(run(['--on-demand-review']).status, 2);
});

test('On Demand: reject missing handoff, cache reuse, gaps, mixed profiles and wrong source clock', () => {
  for (const mutate of [
    d => { delete d.sustained; }, d => { d.sustained.segments.pop(); },
    d => { d.sustained.segments[0].cacheHit = true; },
    d => { d.sustained.segments[1].startFrame += 4096; },
    d => { d.sustained.segments[2].includesDecode = false; },
    d => { d.sustained.segments[3].includesHandoff = false; },
    d => { d.sustained.segments[4].playing = false; },
    d => { d.sustained.segments[5].modelLoaded = false; },
    d => { d.sustained.segments[6].frames += 16384; },
    d => { d.sustained.traceSha256 = d.faults.loop.traceSha256; },
    d => { d.sustained.deviceKey = fingerprint('different'); },
    d => { d.sustained.rate = 48000; }, d => { d.sustained.channels = 1; },
    d => { d.sustained.decks = 3; }, d => { delete d.faults.cancel; },
    d => { d.latency.context.mode = 'on-load'; }, d => { d.soak.context.profile = 'prepare'; },
    d => { d.quality.evidence.components.weights.scope = 'local-on-load'; },
  ]) {
    const data = demandReview();
    mutate(data);
    assert.equal(checkDemand(data).status, 2, String(mutate));
  }
});

test('On Demand: one slow segment, a late mute or a broken boundary veto the review', () => {
  const data = demandReview();
  data.sustained.segments[29].processingNs++;
  data.sustained.segments[2].synchronous = false;
  data.faults.latePad.noLateAction = false;
  data.faults.unsupportedClock.inferencePrevented = false;
  data.latency.series.warm[0].audibleFrame = data.latency.context.sampleRate * 3;
  const result = checkDemand(data);
  assert.equal(result.status, 1, result.stderr);
  const { violations } = JSON.parse(result.stdout);
  for (const label of ['sustained/rtf/max', 'synchronous', 'latePad', 'unsupportedClock', 'latencyMs/max']) {
    assert.ok(violations.some(v => v.includes(label)), label);
  }
});

// Test-only structural examples. No actual controller, audio or approval.
function hardware(mode = 'prepare', decks = 2, purpose = 'baseline') {
  const offline = mode === 'prepare';
  const d = offline ? { quality: dossier() }
    : mode === 'on-load' ? onLoadReview() : demandReview();
  if (!offline && decks === 4) {
    const key = fingerprint('four decks');
    d.deviceKey = key;
    for (const part of [d.quality.measurement, d.latency, d.soak]) {
      Object.assign(part.context, { decks, deviceKey: key });
    }
    d.quality.evidence.measurementSha256 = fingerprint(d.quality.measurement);
    for (const row of d.soak.series.minutes) row.decks.push('a', 'b');
    for (const row of Object.values(d.faults)) row.deviceKey = key;
    if (d.sustained) Object.assign(d.sustained, { decks, deviceKey: key });
  }
  const c = offline ? { ...context, decks } : d.soak.context;
  const capture = (data, id, type) => {
    Object.assign(data, { kind: 'measurement', captureSha256: fingerprint(id),
      context: { ...c, runId: id, corpus: 'unit-test' } });
    if (type === 'playback') {
      for (const row of data.series.minutes) {
        row.source = type;
        if (decks === 4) row.decks.push('a', 'b');
      }
    } else {
      for (const rows of Object.values(data.series)) for (const row of rows) row.source = type;
    }
    return data;
  };
  if (offline) {
    d.pad = capture(pad(), 'pad', 'loopback');
    d.load = capture(example(), 'load', 'monotonic');
    d.soak = capture(soak(), 'burn', 'playback');
  }
  if (purpose === 'performance') d.performance = capture(soak(true), 'show', 'playback');
  const transport = capture(impulse(), 'transport', 'impulse');
  const row = (key, flags) => ({ traceSha256: fingerprint(key),
    ...Object.fromEntries(flags.split(' ').map(flag => [flag, true])) });
  const pads = {};
  for (const deck of ['A', 'B']) {
    pads[deck] = {};
    for (const role of ['vocals', 'drums', 'bass', 'other']) {
      pads[deck][role] = row(deck + role, 'correctPad mute solo release led otherDeckUnchanged');
    }
  }
  const physical = { controller: 'Denon DN-MC4000', firmware: 'test-fw', secondProfile: 'test-midi',
    bindingSha256: fingerprint([mode, purpose, d, transport]), pads,
    playback: row('playback', 'playWithoutWaiting originalUntilReady noDropout'),
    routing: row('routing', 'pflA pflB headphones master pa noCueLeak originalRestored'),
    switching: row('switching', 'mode shift noHotCue noSampler hotplug bankRestored noStuckPad'),
    generic: row('generic', 'learn mute solo noCollision'),
    fallback: row('fallback', 'originalContinuous reasonShown noLateAction noForcedInference'
      + (offline ? ' networkDisconnected noModelStart missingPackage damagedPackage changedOriginal overrideDenied' : '')),
  };
  return { version: 1, mode, purpose, dossier: d, transport, physical };
}

function checkHardware(data, rebind = true) {
  if (rebind) data.physical.bindingSha256 = fingerprint([data.mode, data.purpose, data.dossier, data.transport]);
  return run(['--hardware-review', '-'], () => JSON.stringify(data));
}

test('Hardware: separate cache-only player and producer, live dossiers and show coverage', () => {
  for (const [mode, decks, purpose] of [
    ['prepare', 2], ['prepare', 4, 'performance'], ['on-load', 2], ['on-load', 4, 'performance'],
    ['on-demand', 2, 'performance'], ['on-demand', 4], ['on-demand', 4, 'performance'],
  ]) {
    const data = hardware(mode, decks, purpose);
    const result = checkHardware(data, false);
    assert.equal(result.status, 0, result.stderr ?? result.stdout);
    const report = JSON.parse(result.stdout);
    assert.equal(report.release, false);
    assert.equal(report.requiresManualReview, true);
    assert.equal(report.player.decks, decks);
    assert.equal(report.hardwareSha256, fingerprint(data));
  }
});

test('Hardware: reject missing decks, modes, physical evidence and cross-run substitutions', () => {
  for (const mutate of [
    d => { delete d.physical.pads.B; },
    d => { delete d.physical.pads.A.vocals.led; },
    d => { d.physical.pads.A.drums.traceSha256 = d.physical.routing.traceSha256; },
    d => { d.physical.fallback.traceSha256 = d.dossier.pad.captureSha256; },
    d => { d.physical.controller = 'virtual'; },
    d => { d.physical.firmware = 'unknown'; },
    d => { d.physical.secondProfile = 'none'; },
    d => { d.physical.secondProfile = 'Denon MC4000'; },
    d => { d.dossier.load.context.decks = 4; },
    d => { d.dossier.pad.context.runtime = 'cpu'; },
    d => { d.dossier.load.context.bufferFrames *= 2; },
    d => { d.transport.context.runId = d.dossier.soak.context.runId; },
    d => { d.dossier.pad.context.model = 'other'; },
    d => { d.purpose = 'performance'; },
    d => { d.mode = 'on-demand'; },
  ]) {
    const data = hardware();
    mutate(data);
    assert.equal(checkHardware(data).status, 2, String(mutate));
  }
  const changed = hardware();
  changed.dossier.pad.captureSha256 = fingerprint('replacement');
  assert.equal(checkHardware(changed, false).status, 2);
});

test('Hardware: timing, dropout, drift, Denon and fallback failures accumulate without approval', () => {
  const d = hardware();
  d.dossier.pad.series['cache-hit/mc4000'][0].audibleFrame = 53000;
  d.dossier.load.series['cache-hit'].forEach(r => { r.stemReadyMs = 351; });
  d.dossier.soak.series.minutes[20].dropouts = 1;
  d.transport.series.keylock[8].drums = 2;
  d.physical.pads.B.bass.solo = false;
  d.physical.routing.noCueLeak = false;
  d.physical.switching.noSampler = false;
  d.physical.generic.learn = false;
  d.physical.fallback.noModelStart = false;
  const result = checkHardware(d);
  assert.equal(result.status, 1, result.stderr);
  const report = JSON.parse(result.stdout);
  assert.equal(report.release, false);
  for (const field of ['SC-H02', 'SC-H03', 'SC-H04', 'dropouts', 'B/bass/solo', 'noCueLeak',
    'noSampler', 'generic/learn', 'noModelStart']) {
    assert.ok(report.violations.some(v => v.includes(field)), field);
  }
});

test('Hardware: never credit duplicated live traces, optional show runs or changed devices', () => {
  for (const mutate of [
    d => { d.physical.generic.traceSha256 = d.dossier.faults.overload.traceSha256; },
    d => { d.transport.captureSha256 = d.dossier.sustained.traceSha256; },
    d => { d.transport.context.deviceKey = fingerprint('other'); },
    d => { delete d.dossier.performance; },
    d => { d.purpose = 'baseline'; },
  ]) {
    const d = hardware('on-demand', 2, 'performance');
    mutate(d);
    assert.equal(checkHardware(d).status, 2, String(mutate));
  }
});

test('Hardware: fast relative timing never compensates for blocked original playback', () => {
  for (const [mode, sc] of [['prepare', 'SC-H04'], ['on-load', 'SC-H05'], ['on-demand', 'SC-H06']]) {
    const d = hardware(mode);
    if (mode === 'prepare') {
      for (const row of d.dossier.load.series['cache-hit']) row.deckReadyMs = row.stemReadyMs = 2000;
    }
    d.physical.playback.playWithoutWaiting = false;
    const result = checkHardware(d);
    assert.equal(result.status, 1, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout).violations, [sc + '/playback/playWithoutWaiting']);
    delete d.physical.playback;
    assert.equal(checkHardware(d).status, 2);
  }
});

test('Stem controls and local package labels have all three bundled translations', () => {
  const read = path => readFileSync(new URL('../../../' + path, import.meta.url), 'utf8');
  const keys = new Set();
  for (const file of ['ui/stem-control.slint', 'ui/portable-set.slint']) {
    for (const match of read(file).matchAll(/@tr\(("(?:[^"\\]|\\.)*")\)/g)) keys.add(match[1]);
  }
  assert.ok(keys.has('"Include prepared stems (local only)"'));
  for (const lang of ['de', 'en', 'es']) {
    const po = read('translations/x-drdj-' + lang + '/LC_MESSAGES/drdjpro-ui-spike.po');
    const entries = new Map(Array.from(po.matchAll(/^msgid (".+")\r?\nmsgstr "(.+)"\r?$/gm),
      ([, key, value]) => [key, value]));
    for (const key of keys) assert.ok(entries.get(key)?.trim(), lang + ' ' + key);
  }
});
