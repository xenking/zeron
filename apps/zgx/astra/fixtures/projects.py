#!/usr/bin/env python3
"""Two-project synthetic Harness v1. No Jcode, provider or user account required.

Start with --root DIR --socket SOCK --trace NEW.jsonl. Both drafts may read
the catalog before creating anything. By default A's create reply waits for
B's reply on its independent connection. Use --no-delay for a single panel.
The trace contains project letters, fixture IDs, model choices, counts and
prompt hashes only. Never replace an existing trace, socket, or project file.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import socketserver
import threading
import time

MODELS = ['gpt-5.4', 'gpt-5.3-codex']
EFFORTS = ['medium', 'high']
SPEEDS = [dict(mode=mode, availability='available') for mode in ('standard', 'fast')]
ROUTES = [dict(model=model, provider='Fixture', api_method='fixture', available=True,
               detail='Test route', reasoning_efforts=EFFORTS, speed_options=SPEEDS)
          for model in MODELS] + [
    dict(model='blocked', provider='Fixture', api_method='fixture', available=False,
         detail='Unavailable on this host')]
CAPABILITIES = ['sessions', 'session_search', 'streaming', 'text_framing', 'draft_model_catalog', 'runtime_info',
                'queued_prompts', 'queued_prompt_fifo_v1', 'file_attachments_v1',
                'history_row_ids', 'bounded_history_v1', 'clean_history_v1']


class Session:
    def __init__(self, project, cwd):
        self.project = project
        self.cwd = cwd
        self.sid = 'session-' + project.lower()
        self.model, self.effort, self.speed = MODELS[0], EFFORTS[0], 'standard'
        self.history, self.queue, self.pending = [], [], []
        self.status = 'idle'

    def info(self):
        return dict(session_id=self.sid, working_dir=self.cwd, status=self.status,
                    title='Project ' + self.project)

    def settings(self):
        return dict(model=self.model, effort=self.effort, speed=self.speed)


def log(**fields):
    with trace_lock:
        print(json.dumps(fields), file=trace, flush=True)


class Handler(socketserver.StreamRequestHandler):
    def setup(self):
        super().setup()
        self.done = threading.Event()
        self.lock = threading.Lock()
        self.session = None

    def send(self, event, reply=None, **fields):
        frame = dict(v=1, ev=event, **fields)
        if reply is not None:
            frame['reply_to'] = reply
        with self.lock:
            try:
                self.wfile.write(json.dumps(frame).encode() + b'\n')
                return True
            except OSError:
                self.done.set()
                return False

    def reject(self, packet, reason):
        log(ev='error', operation=packet['req'], reason=reason)
        self.send('error', packet['id'], code='permission_denied', message=reason)

    def create(self, packet):
        cwd = packet.get('working_dir')
        project = projects.get(cwd)
        log(req='create_session', project=project)
        if not project:
            return self.reject(packet, 'Choose fixture project A or B')
        session = Session(project, cwd)
        with sessions_lock:
            if session.sid in sessions:
                return self.reject(packet, 'Duplicate creation')
            sessions[session.sid] = session
        if project == 'A' and not options.no_delay:
            if b_created.wait(options.hold_a):
                time.sleep(0.12)
            else:
                log(ev='timeout', project=project)
        self.attach(packet, session)

    def attach(self, packet, session):
        self.session = session
        if session.pending:
            self.ask(session)
        if not self.send('attached', packet['id'], session=session.info(), pending_ask_ids=session.pending):
            return
        log(ev='attached', session_id=session.sid, project=session.project, operation=packet['req'])
        if packet['req'] == 'attach_session':
            self.after_attach(session)
        elif session.project == 'B':
            b_created.set()

    def after_send(self, session):
        self.send('session_status', session_id=session.sid, status=session.status)
        if session.project == 'A':
            # Synchronize to B's queue, with a fallback for one-project checks.
            threading.Thread(target=self.stream, args=(session,), daemon=True).start()
        else:
            self.reply(session, 'The second project is open.')
            for n in range(1, 13):
                self.reply(session, f'**Check {n}**\n\nVerified module {n} in the second project.\n\nAll tests passed for module {n}.')

    def reply(self, session, body):
        mid = 'reply-' + str(len(session.history))
        session.history.append(dict(id=mid, role='assistant', content=body))
        self.send('text_delta', session_id=session.sid, message_id=mid, text=body)
        self.send('text_done', session_id=session.sid, message_id=mid)

    def ask(self, session):
        self.send('ask_request', session_id=session.sid, request_id='review-a',
                  tool_call_id='question-a', revision=1,
                  questions=[dict(question='Keep the edit in project A?',
                                  options=[dict(label='Keep'), dict(label='Undo')])])
        log(ev='ask_request', project=session.project, session_id=session.sid)

    def stream(self, session):
        self.reply(session, 'Checking the project files.')
        if getattr(options, 'manual_review', False):
            # A draft-only second pane cannot trigger queue_prompt.
            while not (options.root / 'release-review').exists():
                if self.done.wait(0.02) or self.session is not session:
                    return
        else:
            queued.wait(45)
        if self.done.wait(0.18) or self.session is not session:
            return
        self.reply(session, 'Updated src.rs and ran the check.')
        log(ev='text_delta', session_id=session.sid, project=session.project)
        patch = 'Saved\n\nFile diff:\n```diff\n--- src.rs\n+++ src.rs\n@@ -1 +1 @@\n-before\n+after-a\n```'
        for name, output, error in [('edit', patch, None), ('exec', 'Test failed in project A', 'Exit status 7')]:
            call = name + '-a'
            self.send('tool_start', session_id=session.sid, name=name, call_id=call)
            args = dict(file_path='src.rs', old_string='before', new_string='after-a') if name == 'edit' else {}
            self.send('tool_input_delta', session_id=session.sid, call_id=call, delta=json.dumps(args))
            self.send('tool_done', session_id=session.sid, name=name, call_id=call, output=output, error=error)
            session.history.append(dict(role='tool', id=call, content=output,
                                        tool=dict(id=call, name=name, is_error=bool(error), input=args)))
            log(ev='tool_done', session_id=session.sid, tool=name, failed=bool(error))
        session.pending = ['review-a']
        self.ask(session)

    def after_attach(self, session):
        pass

    def action(self, session, packet):
        if (packet['req'] == 'ask_response' and options.host == 'DraftResume'
                and session.pending == ['review-a'] and packet.get('request_id') == 'review-a'):
            response = packet.get('response', {})
            answers = response.get('answers', [])
            if (response.get('revision') == 1 and len(answers) == 1
                    and answers[0].get('selected') == ['Undo']
                    and answers[0].get('comments') == {'Undo': 'Restore this review'}):
                session.pending.clear()
                self.send('ok', packet['id'])
                return
        self.reject(packet, 'Unsupported fixture action')

    def dispatch(self, packet):
        op, tag = packet['req'], packet['id']
        session = self.session
        sid = packet.get('session_id')
        if op == 'create_session':
            return self.create(packet)
        if op == 'attach_session':
            with sessions_lock:
                session = sessions.get(sid)
            if not session:
                return self.reject(packet, 'No such fixture session')
        if op in ('send_message', 'queue_prompt') and session:
            data = packet.get('content', '')
            extra = {}
            if hint := packet.get('system_reminder'):
                extra['reminder_sha256'] = hashlib.sha256(hint.encode()).hexdigest()
            log(req=op, session_id=session.sid, project=session.project, **extra,
                content_sha256=hashlib.sha256(data.encode()).hexdigest(),
                attachments=len(packet.get('attachments', [])), **session.settings())
        else:
            log(req=op, session_id=session.sid if session else None)

        if op == 'hello':
            self.send('hello_ok', tag, version=1, server='projects/1',
                      capabilities=CAPABILITIES + ['openrig_self_host_id=' + options.host])
        elif op == 'ping':
            self.send('pong', tag)
        elif op == 'list_sessions':
            with sessions_lock:
                rows = [s.info() for s in sessions.values()]
            self.send('sessions', tag, sessions=rows, workers={})
        elif op == 'search_sessions':
            query = packet['query']
            with sessions_lock:
                hits = [dict(session_id=s.sid, title=s.info()['title'], role='title',
                             snippet=s.info()['title'], highlights=[], timestamp_ms=1)
                        for s in sessions.values() if query.lower() in s.info()['title'].lower()]
                count = len(sessions)
            self.send('session_search', tag, query=query, titles=hits, messages=[],
                      indexed_sessions=count, truncated=False)
        elif op == 'list_draft_models':
            self.send('draft_models', tag, current=MODELS[0], routes=ROUTES)
        elif op == 'attach_session':
            self.attach(packet, session)
        elif not session or (sid is not None and sid != session.sid):
            self.reject(packet, 'Wrong session on this connection')
        elif op == 'detach_session':
            self.session = None
            self.send('ok', tag)
        elif op == 'list_models':
            self.send('models', tag, session_id=session.sid, models=MODELS, current=session.model)
        elif op == 'get_runtime_info':
            self.send('runtime_info', tag, session_id=session.sid, provider='Fixture',
                      model=session.model, reasoning_effort=session.effort,
                      speed_mode=session.speed, speed_options=SPEEDS, routes=ROUTES)
        elif op == 'set_model':
            model = packet['model']
            if model not in MODELS or model == options.reject_model:
                return self.reject(packet, 'Model unavailable')
            session.model = model
            session.effort, session.speed = EFFORTS[0], 'standard'
            self.send('model_switch', tag, session_id=session.sid, model=model, state='applied')
        elif op == 'set_reasoning_effort':
            if packet['effort'] not in EFFORTS:
                return self.reject(packet, 'Unsupported effort')
            session.effort = packet['effort']
            self.send('ok', tag)
        elif op == 'set_speed_mode':
            if packet['speed_mode'] not in ('standard', 'fast'):
                return self.reject(packet, 'Unsupported speed')
            session.speed = packet['speed_mode']
            self.send('speed_mode_changed', tag, session_id=session.sid,
                      speed_mode=session.speed, speed_options=SPEEDS)
        elif op == 'send_message' or (op == 'queue_prompt' and session.status == 'idle'):
            session.history.append(dict(id='user-' + str(len(session.history)),
                                        role='user', content=packet['content']))
            session.status = 'running'
            if options.ack_delay:
                time.sleep(options.ack_delay)
            if op == 'queue_prompt':
                # GPUI queues the first input on hosts that advertise queued_prompts.
                self.send('ok', tag)
                self.send('soft_interrupt_injected', session_id=session.sid, point='turn_start',
                          client_ids=[packet['client_id']], content=packet['content'])
                log(ev='soft_interrupt_injected', session_id=session.sid, point='turn_start')
            else:
                self.send('message_accepted', session_id=session.sid)
                log(ev='message_accepted', session_id=session.sid)
            self.after_send(session)
        elif op == 'queue_prompt':
            fields = ('client_id', 'content', 'mode', 'images', 'attachments')
            if not any(p['client_id'] == packet['client_id'] for p in session.queue):
                session.queue.append({k: packet[k] for k in fields if k in packet})
            if options.ack_delay:
                time.sleep(options.ack_delay)
            self.send('ok', tag)
            self.send('queued_prompts', session_id=session.sid, prompts=session.queue)
            if session.project == 'B':
                queued.set()
        elif op == 'get_queued_prompts':
            self.send('queued_prompts', tag, session_id=session.sid, prompts=session.queue)
        elif op == 'get_history':
            self.send('history', tag, session_id=session.sid, messages=session.history)
        elif op == 'get_history_page':
            records = [json.dumps(dict(message=message, images=[])) for message in session.history]
            # Bounded pages travel newest first. The SDK assembles them
            # into chronological order after it joins split records.
            fragments = [dict(index=i, start=0, total=len(records[i]), text=records[i])
                         for i in reversed(range(len(records)))]
            self.send('history_page', tag, session_id=session.sid, fragments=fragments, before=None)
        else:
            self.action(session, packet)

    def handle(self):
        try:
            for line in self.rfile:
                self.dispatch(json.loads(line))
        except ConnectionResetError:
            pass
        finally:
            self.done.set()


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--socket', type=Path, required=True)
    parser.add_argument('--trace', type=Path, required=True)
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--host', default='fixture-one')
    parser.add_argument('--no-delay', action='store_true')
    parser.add_argument('--manual-review', action='store_true')
    parser.add_argument('--hold-a', type=float, default=12)
    parser.add_argument('--ack-delay', type=float, default=0)
    parser.add_argument('--reject-model', choices=MODELS)
    options = parser.parse_args()
    os.umask(0o077)
    projects = {str(options.root.absolute() / p): p for p in ('A', 'B')}
    for folder in projects:
        Path(folder).mkdir(parents=True, exist_ok=True)
    try:
        with (options.root / 'A' / 'note.txt').open('x') as note:
            note.write('attached to A')
    except FileExistsError:
        pass
    sessions = {}
    queued = threading.Event()
    trace_lock, sessions_lock, b_created = threading.Lock(), threading.Lock(), threading.Event()
    with options.trace.open('x') as trace:
        with socketserver.ThreadingUnixStreamServer(str(options.socket), Handler) as server:
            server.daemon_threads = True
            print('Ready', flush=True)
            try:
                server.serve_forever()
            except KeyboardInterrupt:
                pass
            finally:
                options.socket.unlink(missing_ok=True)
