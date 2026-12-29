#!/usr/bin/env python3
"""Synthetic loopback Core. Never logs headers, user text or request bodies."""
import argparse
import json
import threading
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import unquote

seat = 'operator@kernel'
action = '/api/mission-control/action'
revision = 'test-r1'
lock = threading.Condition()
stats = {'post': 0, 'recorded': 0, 'get': 0, 'sse': 0, 'messages': 0, 'models': 0}
request = {'qitemId': 'task-1', 'summary': 'Choose the next test', 'tier': 'human-gate',
           'state': 'pending', 'sourceSession': seat, 'destinationSession': 'human@kernel',
           'humanQuestions': [{'id': 'scope', 'question': 'Which check should run?',
                               'options': [{'id': 'smoke', 'label': 'Smoke test'},
                                           {'id': 'full', 'label': 'Full suite'}]}]}
node = {'nodeId': 'operator-1', 'logicalId': 'operator.agent', 'canonicalSessionName': seat,
        'podId': 'pod-1', 'podNamespace': 'Operator', 'runtime': 'jcode', 'lifecycleState': 'running',
        'sessionStatus': 'running', 'agentActivity': {'state': 'working'}, 'inProgressWorkCount': 1,
        'contextUsage': {'availability': 'known', 'usedPercentage': 31.3}, 'model': 'test-model'}
messages = [{'role': 'assistant', 'text': 'Running the synthetic test.', 'id': 'msg-1'}]
binding = 'c' * 64
work = [
    {'qitemId': 'review', 'destinationSession': seat, 'state': 'in-progress', 'summary': 'Review the staged migration'},
    {'qitemId': 'release', 'destinationSession': seat, 'state': 'blocked', 'summary': 'Record the acceptance run'},
    {'qitemId': 'audit', 'destinationSession': 'advisor@kernel', 'state': 'done', 'summary': 'Audit build inputs'},
]
workflow = {'instanceId': 'workflow-example', 'workflowName': 'gated-release', 'status': 'active',
            'currentStepId': 'verify', 'createdBySession': 'advisor@kernel', 'currentFrontier': ['review']}

class Core(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, payload, status=200):
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Connection', 'close')
        self.end_headers()
        self.wfile.write(data)

    def events(self):
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        with lock:
            stats['sse'] += 1
            stats['streams'] = stats.get('streams', 0) + 1
            stats['peak'] = max(stats.get('peak', 0), stats['sse'])
        previous = config.workflow.stat().st_ino if config.workflow else None
        try:
            while True:
                with lock:
                    change = lock.wait(timeout=0.05 if config.workflow else 1)
                    if config.workflow:
                        current = config.workflow.stat().st_ino
                        change = change or current != previous
                        previous = current
                self.wfile.write(b'data: {"kind":"queue.changed"}\n\n' if change else b': keepalive\n\n')
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            with lock:
                stats['sse'] -= 1

    def do_GET(self):
        path = unquote(self.path)
        if path == '/api/activity/events':
            return self.events()
        with lock:
            if path == '/_stats':
                return self.reply(stats)
            stats['get'] += 1
            if config.unavailable and config.unavailable.is_file() and path == config.unavailable.read_text():
                return self.reply({'error': 'Unavailable'}, 503)
            if config.workflow and path == '/api/workflow/w1/trace?full=true&executions=1':
                stats['traces'] = stats.get('traces', 0) + 1
                return self.reply(json.loads(config.workflow.read_text()))
            pending = not stats['recorded']
            routes = {
                '/healthz': {'status': 'ok', 'selfHostId': config.host},
                '/api/hosts': {'ownName': 'Test Mac', 'hosts': []},
                '/api/rigs/summary': [{'id': 'rig-1', 'name': 'kernel', 'lifecycleState': 'running'}],
                '/api/rigs/rig-1/nodes': [] if config.unseated and config.unseated.is_file() else [node],
                '/api/queue/list?attention=1': [request] if pending else [],
                '/api/queue/list?tag=runner-permission&state=pending,in-progress,blocked&limit=100': [],
                '/api/queue/list?limit=101&sort=updated': work + ([request] if pending else []),
                '/api/workflow/list?limit=101': [workflow],
                '/api/activity/parked?rig=kernel': {'rig': {'seats': []}},
                '/api/seat/held-messages/' + seat + '?limit=100&offset=0': {'items': [], 'truncated': False},
                '/api/attention?kind=action': {'sources': [], 'items': [
                    {'id': 'queue:task-1', 'revision': revision, 'answer': {'verb': 'resolve' if config.resolve else 'answer'}}] if pending else []},
                '/api/jcode-conversations': {'seats':[{'seat':seat,'state':'working','binding':
                    'd' * 64 if config.rebound and config.rebound.exists() else binding,'model':node['model']}]},
                '/api/jcode-conversations/' + seat: {'state': 'working', 'binding': binding, 'model': node['model'],
                                                     'canSend': True, 'messages': messages},
                '/api/seat/model-catalog/node/operator-1': {'ok': True,'runtime':'jcode','seat': {'nodeId':'operator-1'},
                                                           'saved': {'model': node['model']}},
            }
            if config.catalog and path in catalog:
                if path.endswith('/review'):
                    stats['review'] = stats.get('review', 0) + 1
                return self.reply(catalog[path])
            if path in routes:
                return self.reply(routes[path])
            return self.reply({'error': 'Unsupported fixture operation'}, 404)

    def do_POST(self):
        path = unquote(self.path)
        size = int(self.headers.get('Content-Length', '0'))
        if not 0 < size <= 65536:
            return self.reply({'ok': False}, 400)
        try:
            payload = json.loads(self.rfile.read(size))
        except ValueError:
            return self.reply({'ok': False}, 400)
        with lock:
            stats['post'] += 1
            if path == action:
                option = payload.get('optionId')
                expected = {
                    'qitemId':'task-1', 'verb':'answer', 'questionId':'scope', 'optionId':option,
                    'expectedRevision': revision, 'actorSession':'human@host', 'authority':'primary-user'
                }
                if config.resolve:
                    expected = {'qitemId':'task-1', 'verb':'resolve', 'decision':'Please run both tests.',
                                'expectedRevision':revision, 'actorSession':'human@host', 'authority':'primary-user'}
                if stats['recorded'] or (not config.resolve and option not in ('smoke','full')) or payload != expected or config.refuse:
                    return self.reply({'ok':False, 'detail':'The fixture revision changed.'}, 409)
                stats['recorded'] += 1
                lock.notify_all()
                if config.drop:
                    self.close_connection = True
                    return
                return self.reply({'ok':True})
            if path == '/api/jcode-conversations/' + seat and payload.get('binding') == binding:
                stats['messages'] += 1
                messages.append({'role':'user','text':'Synthetic message received','id':str(len(messages))})
                lock.notify_all()
                return self.reply({'delivered':True})
            if path == '/api/seat/set-model/node/operator-1' and payload.get('model'):
                stats['models'] += 1
                node['model']=payload['model']
                lock.notify_all()
                return self.reply({'ok':True, 'seat': {'nodeId':'operator-1'}, 'to':node['model'], 'applied':'now'})
            return self.reply({'ok':False, 'detail':'Unknown fixture action'}, 409)

if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--port', type=int, default=0)
    parser.add_argument('--host', default='fixture-host', help='Synthetic selfHostId')
    parser.add_argument('--session', default='session_1')
    parser.add_argument('--drop',action='store_true')
    parser.add_argument('--refuse',action='store_true')
    parser.add_argument('--edit', action='store_true')
    parser.add_argument('--resolve', action='store_true')
    parser.add_argument('--repair', action='store_true')
    parser.add_argument('--rebound', type=Path)
    parser.add_argument('--unavailable', type=Path)
    parser.add_argument('--unseated', type=Path)
    parser.add_argument('--workflow', type=Path)
    parser.add_argument('--catalog', action='store_true')
    config = parser.parse_args()
    if config.workflow:
        workflow = json.loads(config.workflow.read_text())['instance']
    if config.edit:
        request['summary'] = 'Keep the proposed edit?'
        request['body'] = 'src/cache.rs · Skip expired entries before lookup.'
        request['humanQuestions'][0].update(question=request['summary'], options=[
            {'id':'smoke', 'label':'Keep edit', 'recommended':True}, {'id':'full', 'label':'Request changes'}])
    if config.resolve:
        request.pop('humanQuestions')
        request['summary'] = 'Which checks should run before merging?'
    if config.repair:
        request['tags'] = ['context-repair:fixture']
    if config.catalog:
        fixtures = Path(__file__).resolve().parents[1] / 'vendor/jcode-desktop-openrig/tests/fixtures'
        catalog = {path: json.loads((fixtures / (capture + '.json')).read_text()) for path, capture in {
            '/api/specs/library': 'build-specs-get',
            '/api/specs/library/workflow:basic-loop:1/review': 'build-workflow-review-get',
            '/api/context-packs/library': 'build-packs-get',
            '/api/agent-images/library': 'build-images-get',
            '/api/plugins': 'build-plugins-get',
            '/api/skills/library': 'build-skills-get',
            '/api/gateway/connections': 'connections',
            '/api/provider/status': 'usage',
            '/api/provider/usage/hosts': 'usage_hosts',
            '/api/telemetry/usage/cost': 'cost',
        }.items()}
    node['nativeRef'] = config.session
    with ThreadingHTTPServer(('127.0.0.1', config.port), Core) as server:
        print(f'http://127.0.0.1:{server.server_port}', flush=True)
        server.serve_forever()
