"""Exercise the gateway's wire-byte boundary with disposable CPU backends."""

import json
import tempfile
import unittest
import urllib.error
import urllib.request
from pathlib import Path

from support import Rack


LIMIT = 32 * 1024 * 1024
MODEL = 'local-primary'
REASONING = 'reasoning-placeholder'
TOOL = dict(name='fixture_tool', arguments=json.dumps({'path': 'a\\b', 'count': 2}))


def transcript(protocol, stream, size):
    if protocol == 'chat/completions':
        tool = dict(id='call_fixture', type='function', function=TOOL)
        message = dict(role='assistant', reasoning_content=REASONING, content='answer',
                       tool_calls=[tool])
        usage = dict(prompt_tokens=5, completion_tokens=8, total_tokens=13)
        if stream:
            data = dict(model=MODEL, choices=[dict(index=0, delta=message)])
            final = dict(model=MODEL, choices=[], usage=usage)
            body = f'data: {json.dumps(data)}\n\ndata: {json.dumps(final)}\n\ndata: [DONE]\n\n'
        else:
            body = json.dumps(dict(model=MODEL, choices=[dict(message=message)], usage=usage))
    else:
        output = [dict(type='reasoning', id='rs_fixture',
                       summary=[dict(type='summary_text', text=REASONING)]),
                  dict(type='function_call', call_id='call_fixture', **TOOL)]
        result = dict(model=MODEL, status='completed', output=output,
                      usage=dict(input_tokens=5, output_tokens=8, total_tokens=13))
        if stream:
            event = dict(type='response.completed', response=result)
            body = f'event: response.completed\ndata: {json.dumps(event)}\n\n'
        else:
            body = json.dumps(result)
    padding = b'x' * (size - len(body.encode()) + len(REASONING))
    return body.encode().replace(REASONING.encode(), padding, 1)


def post(url, call):
    key, body = call
    request = urllib.request.Request(url, data=json.dumps(body).encode(),
                                     headers={'Content-Type': 'application/json',
                                              'Idempotency-Key': key})
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.headers.get_content_type(), response.read()


def configure(config):
    config['limits'] = dict(max_response_bytes=LIMIT)
    profile = next(p for p in config['profiles'] if p['tag'] == MODEL)
    profile.update(streaming=True, protocols=['chat_completions', 'responses'],
                   inference_seconds=20)


class InferenceResponseBudgetTests(unittest.TestCase):
    def test_gateway_accepts_exact_limit_and_rejects_one_byte_over(self):
        with tempfile.TemporaryDirectory(prefix='rack-response-budget-') as root:
            rack = Rack(root, configure=configure)
            try:
                demand = rack.wait(rack.acquire('athba', MODEL, 'low'))
                wire = Path(root) / 'wire-response'
                rack.controls(MODEL, wire_response=str(wire))
                for protocol in ('chat/completions', 'responses'):
                    url = f'http://{rack.address}' + demand['gateway_path'] + '/' + protocol
                    for stream in (False, True):
                        with self.subTest(protocol=protocol, stream=stream):
                            self.check_boundary(wire, url, (protocol, stream))
                self.assertEqual(rack.counts('dispatch')[MODEL], 12)
            finally:
                rack.close()

    def check_boundary(self, wire, url, mode):
        protocol, stream = mode
        body = dict(model=MODEL, stream=stream)
        if protocol == 'chat/completions':
            body.update(messages=[dict(role='user', content='fixture')], max_tokens=16)
        else:
            body.update(input='fixture', max_output_tokens=16)

        exact = transcript(protocol, stream, LIMIT)
        self.assertEqual(len(exact), LIMIT)
        wire.write_bytes(exact)
        key = f'{protocol.replace("/", "-")}-{stream}'
        content_type, response = post(url, (f'{key}-exact', body))
        self.assertEqual(content_type, 'text/event-stream' if stream else 'application/json')
        # Compare every decoded field and stream event, including the end marker.
        self.assertEqual(self.events(response, stream), self.events(exact, stream))

        # Append legal wire whitespace, leaving the protocol content itself valid.
        with wire.open('ab') as output:
            output.write(b'\n')
        with self.assertRaises(urllib.error.HTTPError) as oversized:
            post(url, (f'{key}-oversized', body))
        with oversized.exception as error:
            self.assertEqual(error.code, 409)
            failure = json.load(error)
            self.assertEqual(failure['error'], 'invocation_failed')
            self.assertEqual(failure['detail']['reason'], 'backend_response_oversized')

        small = transcript(protocol, stream, 1024)
        wire.write_bytes(small)
        self.assertEqual(self.events(post(url, (f'{key}-followup', body))[1], stream),
                         self.events(small, stream))

    @staticmethod
    def events(wire, stream):
        if not stream:
            return json.loads(wire)
        return [json.loads(line[6:]) if line.startswith(b'data: {') else line
                for line in wire.splitlines() if line]
