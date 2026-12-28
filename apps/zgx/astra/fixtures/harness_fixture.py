#!/usr/bin/env python3
"""Synthetic Harness v1 for the native UI acceptance run alongside rig_fixture.py.

No account or Jcode installation is used. Existing sockets are never replaced.
Print only operation names and counts. Send SIGINT to finish.
"""
import argparse
import collections
import json
import os
import pathlib
import socketserver
import tempfile
import threading
import time


class Handler(socketserver.StreamRequestHandler):
    def setup(self):
        super().setup()
        self.done = threading.Event()
        self.lock = threading.Lock()
        self.completed = None
        self.session = None

    def send(self, event, reply=None, **kwargs):
        frame = dict(v=1, ev=event, **kwargs)
        if reply is not None:
            frame['reply_to'] = reply
        try:
            with self.lock:
                self.wfile.write(json.dumps(frame).encode() + b'\n')
        except (BrokenPipeError, ConnectionResetError, OSError):
            self.done.set()

    def stream(self, session_id):
        self.send('session_status', session_id=session_id, status='generating')
        self.send('model_info', session_id=session_id, provider='Fixture', model='test-model',
                  reasoning_effort='high', account_label='Local test')
        self.send('token_usage', session_id=session_id, input=1200, output=82,
                  prompt_tokens=31290, effective_budget=100000)
        parts = ['I checked the workspace and started the acceptance run.',
                 ' The existing session is still active.',
                 ' You can review the pending request in Inbox.']
        if options.label:
            parts[0] = options.label + ' · ' + parts[0]
        for chunk in parts:
            if self.done.wait(0.35) or self.session != session_id:
                return
            self.send('text_delta', session_id=session_id, message_id='live', text=chunk)
        self.send('text_done', session_id=session_id, message_id='live')
        if options.finish_after and not self.done.wait(options.finish_after) and self.session == session_id:
            self.completed = dict(id='live', role='assistant', content=''.join(parts))
            self.send('turn_done', session_id=session_id, success=True)

    def search(self, tag, query, title):
        if query == options.slow_query and self.done.wait(options.delay_seconds):
            return
        snippet = options.label + ' · ' + query if options.label else 'Workspace checks'
        self.send('session_search', tag, query=query, titles=[dict(
            session_id=options.session, title=title, role='title',
            snippet=snippet, highlights=[], timestamp_ms=1
        )], messages=[], indexed_sessions=1, truncated=False)

    def handle(self):
        for line in self.rfile:
            packet = json.loads(line)
            request = packet['req']
            tag = packet['id']
            with counters_lock:
                counts[request] += 1
                print(request, counts[request], flush=True)
            session = dict(session_id=options.session, title='Operator · Workspace checks',
                           status='running', working_dir=directory)
            if options.label:
                session['title'] = options.label + ' · Workspace checks'
            if request == 'hello':
                self.send('hello_ok', tag, version=1, server='fixture/1',
                          capabilities=['sessions', 'streaming', 'queued_prompts', 'text_framing',
                                        'session_search', 'bounded_history_v1', 'clean_history_v1',
                                        'history_row_ids', 'openrig_self_host_id=' + options.host]
                               + (['file_attachments_v1'] if options.attachments else []))
            elif request == 'ping':
                self.send('pong', tag)
            elif request == 'list_sessions':
                self.send('sessions', tag, sessions=[session], workers={})
            elif request == 'search_sessions':
                args = (tag, packet['query'], session['title'])
                if packet['query'] == options.slow_query:
                    # Let a newer search finish before the older request is answered.
                    threading.Thread(target=self.search, args=args, daemon=True).start()
                else:
                    self.search(*args)
            elif packet.get('session_id') != options.session:
                self.send('error', tag, code='unknown_session', message='Fixture session only')
            elif request == 'attach_session':
                self.session = options.session
                self.send('session_recovery', session_id=self.session, continuation_message='',
                          reconnect_notice='Recovering current progress')
                self.send('attached', tag, session=session, pending_ask_ids=[])
                threading.Thread(target=self.stream, args=(self.session,), daemon=True).start()
            elif request in ('get_history', 'get_history_page'):
                messages = [dict(id='row:1', role='user', content='Check the workspace before we run the full suite.'),
                            dict(id='row:2', role='assistant', content='The local checkout is ready.'),
                            dict(id='row:3', role='user', content='Continue the test and wait for my decision.')]
                if options.label:
                    messages[0]['content'] = options.label + ' · ' + messages[0]['content']
                if self.completed:
                    messages.append(self.completed)
                if request == 'get_history':
                    self.send('history', tag, session_id=self.session, messages=messages)
                else:
                    records = [json.dumps(dict(message=message, images=[])) for message in messages]
                    if options.history_image:
                        picture = dict(media_type='image/png', data='jcode-lazy:' + image_id,
                                       label='Sketch.png', source=dict(kind='user_input'),
                                       anchor=dict(kind='user_prompt', ordinal=0))
                        records[2] = json.dumps(dict(message=messages[2], images=[picture]))
                    fragments = [dict(index=i, start=0, total=len(records[i]), text=records[i])
                                 for i in reversed(range(len(records)))]
                    self.send('history_page', tag, session_id=self.session, fragments=fragments, before=None)
            elif request == 'get_session_image' and options.history_image and self.session and packet['image_id'] == image_id:
                offset = packet['offset']
                self.send('session_image', tag, session_id=self.session, image_id=image_id,
                          media_type='image/png', offset=offset, total=len(options.history_image),
                          data=options.history_image[offset:offset + 48])
            elif request == 'queue_prompt' and options.attachments and self.session:
                queue.append({k: packet[k] for k in (
                    'client_id', 'content', 'mode', 'images', 'attachments') if k in packet})
                self.send('ok', tag)
            elif request == 'get_queued_prompts':
                self.send('queued_prompts', tag, session_id=self.session, prompts=queue)
            elif request == 'detach_session':
                self.session = None
                self.send('ok', tag)
            elif request == 'list_models':
                self.send('models', tag, session_id=self.session, models=['test-model'], current='test-model')
            else:
                self.send('error', tag, code='permission_denied', message='Read-only fixture')

    def finish(self):
        self.done.set()
        super().finish()


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--socket', type=pathlib.Path, required=True)
    parser.add_argument('--host', default='fixture-host')
    parser.add_argument('--attachments', action='store_true')
    parser.add_argument('--history-image')
    parser.add_argument('--session', default='session_1')
    parser.add_argument('--finish-after', type=float, default=0)
    parser.add_argument('--label', default='')
    parser.add_argument('--slow-query')
    parser.add_argument('--delay-seconds', type=float, default=5)
    options = parser.parse_args()
    os.umask(0o077)
    counts = collections.Counter()
    queue = []
    image_id = 'img_' + 'a' * 32
    counters_lock = threading.Lock()
    with tempfile.TemporaryDirectory(prefix='astra-ui-') as directory:
        pathlib.Path(directory, 'README.md').write_text('# Workspace checks\n')
        with socketserver.ThreadingUnixStreamServer(str(options.socket), Handler) as server:
            server.daemon_threads = True
            print('Ready', flush=True)
            try:
                server.serve_forever()
            except KeyboardInterrupt:
                pass
            finally:
                options.socket.unlink(missing_ok=True)
