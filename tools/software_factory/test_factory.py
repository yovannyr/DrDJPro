import copy
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import factory


class FactoryTests(unittest.TestCase):
    def test_matrix_requires_unique_spec_qualified_rows_and_keeps_split_ownership(self):
        row = '| FR-002 | links | rechts | P16a.1, P16b.3 | Offen |'
        matrix = '## Spec 16: Pads\n' + row
        self.assertEqual(factory.matrix_owners(matrix), {(16, 'FR-002'): {'P16a.1', 'P16b.3'}})
        with self.assertRaisesRegex(ValueError, 'doppelte ID'):
            factory.matrix_owners(matrix + '\n' + row)
        with self.assertRaisesRegex(ValueError, 'fehlende Spec'):
            factory.matrix_owners(row)

    def test_coverage_rejects_missing_or_misassigned_audit_entries(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            spec = root / 'spec.md'
            spec.write_text('- **FR-001**: Track auswählen', encoding='utf-8')
            matrix = root / 'matrix.md'
            matrix.write_text('## Spec 9: Automix\n| FR-001 | Track auswählen | P09a.1 | Offen |', encoding='utf-8')
            registry = {'items': [{'spec': 9, 'id': 'P09a.1', 'requirements': ['FR-001']}]}
            entry = {'spec': 9, 'id': 'FR-001', 'zustaendiger_slice': 'P09a.1'}
            path = root / 'G01_AUDIT_STATUS.json'
            with patch.object(factory, 'MATRIX', matrix), patch.object(factory, 'planned_spec_files', return_value={9: spec}):
                path.write_text(json.dumps({'eintraege': [entry]}), encoding='utf-8')
                factory.validate_coverage(registry)
                for entries in ([], [dict(entry, zustaendiger_slice='P09b.1')], [entry, entry]):
                    with self.subTest(entries=entries):
                        path.write_text(json.dumps({'eintraege': entries}), encoding='utf-8')
                        with self.assertRaises(ValueError):
                            factory.validate_coverage(registry)

    @classmethod
    def setUpClass(cls):
        cls.registry = factory.extract_registry()
        cls.nodes = {x['id']: x for x in cls.registry['items']}

    def test_plan_coverage_and_first_slice(self):
        self.assertEqual(len(self.nodes), 233)
        self.assertEqual(sum(x['kind'] == 'package' for x in self.nodes.values()), 50)
        state = {'version': 1, 'slices': {}}
        self.assertEqual([x['id'] for x in self.registry['items'] if factory.ready(x, self.nodes, state)], ['G01'])
        self.assertFalse(factory.ready(self.nodes['P03a.1'], self.nodes, state))

    def test_packages_require_all_children_and_evidence(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            proof = root / 'proof.json'
            proof.write_text('{}', encoding='utf-8')
            state = {'version': 1, 'slices': {}}
            for child in self.nodes['P01a']['children']:
                state['slices'][child] = {'status': 'complete', 'evidence': 'proof.json', 'evidence_sha256': factory.digest(proof)}
            with patch.object(factory, 'ROOT', root):
                self.assertTrue(factory.complete('P01a', self.nodes, state))
                proof.write_text('changed', encoding='utf-8')
                self.assertFalse(factory.complete('P01a', self.nodes, state))

    def test_rejects_cycle_and_missing_dependency(self):
        data = copy.deepcopy(self.registry)
        data['items'][0]['dependencies'] = [data['items'][0]['id']]
        with self.assertRaisesRegex(ValueError, 'Zyklisch'):
            factory.validate(data)
        data['items'][0]['dependencies'] = ['G99']
        with self.assertRaisesRegex(ValueError, 'Unbekannte'):
            factory.validate(data)

    def test_all_planned_requirements_match_assignments(self):
        assigned = {(x.get('spec'), req) for x in self.registry['items'] for req in x['requirements']}
        declared = {
            (number, req)
            for number, path in factory.planned_spec_files(self.registry).items()
            for req in factory.declared_requirements(path)
        }
        self.assertSetEqual(declared, assigned)
        self.assertEqual(sum(len(x['requirements']) for x in self.nodes.values() if x['id'].startswith('Q')), 200)

    def test_pilot_counts_only_specs_in_the_plan(self):
        registry = {'items': [{'id': 'Q01', 'spec': 1}]}
        with tempfile.TemporaryDirectory() as temp, patch.object(factory, 'ROOT', Path(temp)):
            for name in ('1-planned', '26-later'):
                path = Path(temp) / 'docs/specs' / name / 'spec.md'
                path.parent.mkdir(parents=True)
                path.write_text('- **FR-001**: first\n### SC-001: success\nSee also FR-025-006.', encoding='utf-8')
            with patch.object(factory, 'command_output', return_value=''):
                report = factory.g01_baseline(registry)
            self.assertIn('1 Specs, 1 verschiedene specbezogene FR und 1 SC', report)

    def test_planned_spec_requires_one_source(self):
        registry = {'items': [{'id': 'Q26', 'spec': 26}]}
        with tempfile.TemporaryDirectory() as temp, patch.object(factory, 'ROOT', Path(temp)):
            with self.assertRaisesRegex(ValueError, 'Spec 26:.*0 gefunden'):
                factory.planned_spec_files(registry)
            path = Path(temp) / 'docs/specs/26-crash-handler/spec.md'
            path.parent.mkdir(parents=True)
            path.touch()
            self.assertEqual(factory.planned_spec_files(registry), {26: path})
            duplicate = Path(temp) / 'docs/specs/26-copy/spec.md'
            duplicate.parent.mkdir()
            duplicate.touch()
            with self.assertRaisesRegex(ValueError, 'Spec 26:.*2 gefunden'):
                factory.planned_spec_files(registry)

    def test_blocked_slice_is_not_ready(self):
        state = {'version': 1, 'slices': {'G01': {'status': 'blocked', 'reason': 'open'}}}
        self.assertFalse(factory.ready(self.nodes['G01'], self.nodes, state))
        self.assertFalse(factory.ready(self.nodes['G02'], self.nodes, state))

    def test_g01_cannot_finish_with_incomplete_attestation(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            evidence = root / 'evidence.json'
            evidence.write_text(json.dumps({'slice': 'G01', 'open_blockers': [], 'checks': [{'command': 'test', 'result': 'passed'}]}), encoding='utf-8')
            with patch.object(factory, 'ROOT', root), patch.object(factory, 'load_registry', return_value=self.registry), patch.object(factory, 'load_state', return_value={'version': 1, 'slices': {}}):
                self.assertEqual(factory.main(['finish', 'G01', '--evidence', 'evidence.json']), 1)

    def test_stale_plan_refuses_execution(self):
        with tempfile.TemporaryDirectory() as temp:
            fake_plan = Path(temp) / 'plan.md'
            fake_plan.write_text('changed', encoding='utf-8')
            fake_registry = Path(temp) / 'registry.json'
            fake_registry.write_text(__import__('json').dumps(self.registry), encoding='utf-8')
            with patch.object(factory, 'PLAN', fake_plan), patch.object(factory, 'REGISTRY', fake_registry):
                with self.assertRaisesRegex(ValueError, 'geändert'):
                    factory.load_registry()

    def test_source_digest_ignores_checkout_line_endings(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / 'plan.md'
            path.write_bytes(b'one\ntwo\n')
            expected = factory.source_digest(path)
            path.write_bytes(b'one\r\ntwo\r\n')
            self.assertEqual(factory.source_digest(path), expected)

    def test_pilot_preserves_existing_report(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'docs/specs').mkdir(parents=True)
            report = root / 'docs/specs/G01_FACTORY_PILOT.md'
            report.write_text('existing', encoding='utf-8')
            with patch.object(factory, 'ROOT', root), patch.object(factory, 'load_registry', return_value=self.registry), patch.object(factory, 'load_state', return_value={'version': 1, 'slices': {}}):
                self.assertEqual(factory.main(['pilot-g01']), 1)
            self.assertEqual(report.read_text(encoding='utf-8'), 'existing')


if __name__ == '__main__':
    unittest.main()
