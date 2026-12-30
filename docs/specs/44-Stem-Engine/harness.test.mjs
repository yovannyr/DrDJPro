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
