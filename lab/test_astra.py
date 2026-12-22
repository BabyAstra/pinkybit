"""Offline exercise. The sample edit is handwritten, never fetched or published."""
import base64
import copy
import json
import os
import sys
import unittest
from unittest.mock import patch
import astra

MINT = 'A' * 43
SHA = 'a' * 40
SAMPLE = {
    'before': '                        self.expect(arg, sig.map_or(Int, |s| s.0[i]))?;',
    'after': '''                        if sig.is_some() {
                            if let ExprKind::Var(n) = &arg.kind {
                                if matches!(self.lookup(n, arg.span)?.ty, Type::Array(_)) {
                                    return Err(self.err(
                                        "E_ARRAY_ARGUMENT",
                                        format!("cannot pass local array '{n}' to '{name}'"),
                                        arg.span,
                                    ));
                                }
                            }
                        }
                        self.expect(arg, sig.map_or(Int, |s| s.0[i]))?;''',
    'program': 'fn first(x: int) -> int { return x; } fn main() -> int { let stars = [8, 2, 5]; return first(stars); }',
    'span': 'stars', 'code': 'E_ARRAY_ARGUMENT',
    'message': "cannot pass local array 'stars' to 'first'",
}
PROFILE = {'agent': {'id': 'star', 'name': 'Baby Astra', 'symbol': 'BABYASTRA', 'mint': MINT,
                     'paused': 0, 'status': 'live', 'wallet': 'never-copy-this'},
           'mission': {'parts': [{'body': 'Can a helper read three stars?', 'created_at': 7}]},
           'posts': [{'kind': 'reply', 'body': 'never-copy-this', 'created_at': 8}]}


class Lab(unittest.TestCase):
    def setUp(self):
        env = patch.dict(os.environ, {'GITHUB_REPOSITORY': 'local/pinkybit', 'GITHUB_SHA': SHA,
                         'GH_TOKEN': 'fake-github-value', 'ASTRA_MODEL': 'fixture',
                         'ASTRA_VENICE_KEY': 'fake-venice-value'}, clear=True)
        env.start()
        self.addCleanup(env.stop)

    def test_roundtrip(self):
        writes = []
        def mock(host, path, token=None, data=None):
            if host == 'astragentic.space':
                self.assertIsNone(token)
                return PROFILE
            if host == 'api.venice.ai':
                self.assertEqual(token, 'fake-venice-value')
                self.assertNotRegex(json.dumps(data), 'fake-|never-copy-this')
                return {'choices': [{'finish_reason': 'stop', 'message': {'content': json.dumps(SAMPLE)}}]}
            self.assertEqual(host, 'api.github.com')
            self.assertEqual(token, 'fake-github-value')
            if data:
                self.assertNotRegex(json.dumps(data), 'fake-|never-copy-this')
                writes.append((path, data))
                return {'sha': 'b' * 40}
            if path.endswith('/main'):
                return {'object': {'sha': SHA}}
            if '/git/commits/' in path:
                return {'tree': {'sha': 'b' * 40}}
            return []
        with patch.object(astra, 'request', mock):
            astra.publish(astra.propose(MINT))
        self.assertEqual([p.rsplit('/',1)[1] for p, _ in writes], ['trees','commits','refs','pulls'])
        self.assertEqual([d['path'] for d in writes[0][1]['tree']], [astra.CHECK, astra.TEST])
        self.assertTrue(writes[2][1]['ref'].startswith('refs/heads/codex/baby-astra-'))
        self.assertTrue(writes[-1][1]['draft'])

    def test_reject(self):
        for changes in [{'path': '.github/workflows/test.yml'}, {'after': 'std::env::vars()'},
                        {'message': 'sk-' + 'z' * 24}, {'before': 'not found'}, {'span': 'missing'}]:
            with self.assertRaises(ValueError):
                astra.files({'key': '0'*16, 'edit': {**SAMPLE, **changes}})
        with self.assertRaises(ValueError):
            astra.public_entry(PROFILE, 'B'*43)
        paused = copy.deepcopy(PROFILE)
        paused['agent']['paused'] = 1
        self.assertIsNone(astra.public_entry(paused, MINT))
        with patch.object(astra, 'github', return_value=[{'head': {'ref': astra.PREFIX+'old'}}]):
            self.assertFalse(astra.idle(astra.PREFIX+'new'))
        with patch.object(astra, 'github', side_effect=[[], [{'state': 'closed'}]]):
            self.assertFalse(astra.idle(astra.PREFIX+'same'))

    def test_distinct_stage_paths(self):
        data = {'key': '0'*16, 'edit': SAMPLE}
        os.environ['CANDIDATE'] = base64.b64encode(json.dumps(data).encode()).decode()
        os.environ['RUNNER_TEMP'] = '/fixture'
        with patch.object(sys, 'argv', ['astra.py', 'stage']), \
                patch.object(astra, 'files', return_value=astra.files(data)), \
                patch.object(astra.Path, 'mkdir'), \
                patch.object(astra.Path, 'write_text'), \
                patch.object(astra.Path, 'open', autospec=True) as op:
            astra.main()
            paths = [str(c.args[0]) for c in op.call_args_list if c.args[1:] == ('x',)]
            self.assertEqual(paths, ['/fixture/proposal/compiler/check.rs', '/fixture/proposal/tests/check.rs'])


if __name__ == '__main__':
    unittest.main()
