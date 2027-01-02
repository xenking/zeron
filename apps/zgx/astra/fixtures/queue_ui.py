"""Isolated SDK peer for native composer and per-session waiting states."""
from pathlib import Path
import socketserver
import sys
import threading
from types import SimpleNamespace

sys.dont_write_bytecode = True
import projects as server


class Handler(server.Handler):
    def send(self, event, reply=None, **fields):
        if event in ('connection_phase', 'rollout_admission'):
            server.log(ev=event, **fields)
        return super().send(event, reply, **fields)

    def after_attach(self, session):
        if scenario not in ('banners', 'queued-hold'):
            return
        if session.project == 'A':
            self.send('connection_phase', session_id=session.sid,
                      phase="waiting for egress proxy 'test': timed out")
        else:
            self.send('rollout_admission', session_id=session.sid, hold=dict(
                phase='checkpointing', rollout_id='rollout-B', cancellable=True,
                blockers=[], deadline_unix_ms=2_000_000_000_000))

    def release(self, op, sid):
        # Deliberately separate the ACK from the actual end of the wait.
        while not self.done.wait(0.01):
            if (root / op).exists():
                if op == 'retry_egress':
                    self.send('connection_phase', session_id=sid, phase='retrying (2/4)')
                else:
                    self.send('rollout_admission', session_id=sid, hold=None)
                return

    def action(self, session, packet):
        op = packet['req']
        key = packet.get('prompt_id', packet.get('client_id'))
        if op == 'interrupt_queued_prompts':
            key = packet['ids'][0]
        server.log(ev='received', action=op, attached=session.sid,
                   requested=packet.get('session_id'), key=key,
                   mode=packet.get('mode'), ids=packet.get('ids'), rollout=packet.get('rollout_id'))
        if op in ('retry_egress', 'cancel_rollout'):
            self.send('ok', packet['id'])
            threading.Thread(target=self.release, args=(op, session.sid), daemon=True).start()
            return
        item = next((p for p in session.queue if p['client_id'] == key), None)
        if item and op == 'set_queued_prompt_mode':
            item['mode'] = packet['mode']
        elif item and op == 'set_queued_prompt_editing':
            item['editing'] = packet['editing']
        elif item and op == 'edit_queued_prompt':
            item.update(content=packet['content'], editing=False)
            return self.send('queued_prompt_edited', packet['id'], session_id=session.sid,
                             prompt_id=key, outcome='edited')
        elif item and op in ('interrupt_queued_prompt', 'interrupt_queued_prompts'):
            before = session.queue[:]
            keys = packet.get('ids', [key])
            selected = [p for p in before if p['client_id'] in keys and not p.get('editing')]
            if [p['client_id'] for p in selected] != keys:
                return self.reject(packet, 'Queue changed')
            content = '\n'.join(p['content'] for p in selected)
            session.queue[:] = [p for p in before if p not in selected]
        elif item and op == 'remove_queued_prompt':
            session.queue.remove(item)
            return self.send('queued_prompt_removed', packet['id'], session_id=session.sid,
                             prompt_id=key, outcome='removed')
        else:
            return self.reject(packet, 'Unexpected operation')
        self.send('ok', packet['id'])
        if op == 'set_queued_prompt_mode' and scenario == 'steer':
            session.queue.remove(item)
            self.send('soft_interrupt_injected', session_id=session.sid, point='C',
                      client_ids=[key], content=item['content'], tools_skipped=2)
            self.send('queued_prompts', session_id=session.sid, prompts=[item])
        if op == 'interrupt_queued_prompts':
            reason = 'failure' if scenario == 'queue-failure' else 'interrupted'
            self.send('turn_stopped', session_id=session.sid, reason=reason,
                      message='Turn force stopped by user' if reason == 'interrupted' else 'Provider unavailable')
            self.send('turn_done', session_id=session.sid, success=False, stop_reason=reason)
            if reason == 'interrupted':
                session.history.append(dict(id='sent', role='user', content=content))
                self.send('soft_interrupt_injected', session_id=session.sid, point='turn_start',
                          client_ids=keys, content=content)
                self.send('session_status', session_id=session.sid, status='generating')
                # Race a stale snapshot against the delivery receipt.
                self.send('queued_prompts', session_id=session.sid, prompts=before)


if __name__ == '__main__':
    root, scenario = Path(sys.argv[1]), sys.argv[2]
    server.options = SimpleNamespace(host='queue-host', no_delay=True, ack_delay=0)
    server.CAPABILITIES.extend(['queued_prompt_mutations_v1', 'queued_prompt_editing'])
    server.trace_lock, server.sessions_lock = threading.Lock(), threading.Lock()
    if scenario in ('queue', 'queue-failure', 'mixed', 'defaults'):
        server.CAPABILITIES.extend(['turn_stop_reasons', 'queued_prompt_batch_interrupt_v1'])
    server.queued = threading.Event()
    server.sessions, server.projects = {}, {}
    for project in ('A', 'B'):
        folder = root / project
        folder.mkdir()
        session = server.Session(project, str(folder))
        session.history.append(dict(id='first', role='user', content='Keep running in ' + project))
        session.status = 'running'
        if scenario in ('queue', 'queued-hold', 'queue-failure', 'editing', 'steer'):
            # A row identifier is unique only within one session.
            session.queue.append(dict(client_id='same', mode='queue', editing=scenario == 'editing', content='Follow up in ' + project))
        if scenario == 'mixed':
            session.queue.extend([
                dict(client_id='later', mode='queue', content='Run the full test suite when you finish'),
                dict(client_id='guide', mode='steer', content='Keep the existing keyboard shortcuts'),
                dict(client_id='paused', mode='queue', editing=True, content='Check the mobile layout'),
            ])
        server.sessions[session.sid] = session
    with (root / 'trace.jsonl').open('x') as server.trace:
        with socketserver.ThreadingUnixStreamServer(str(root / 'api.sock'), Handler) as peer:
            peer.daemon_threads = True
            print('Ready', flush=True)
            peer.serve_forever()
