"""Exercise the packaged ACP engine, including disk persistence, without a provider key."""
import json
import os
import subprocess
import sys
import tempfile
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


hosted_windows = os.name == 'nt' and os.environ.get('VOUY_TEST_RUNNER') == 'github-hosted'


class LocalModel(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers['Content-Length']))
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        for delta, reason in [({'role': 'assistant', 'content': 'saved reply'}, None), ({}, 'stop')]:
            chunk = {'id': 'test', 'object': 'chat.completion.chunk', 'model': 'local-model',
                     'choices': [{'index': 0, 'delta': delta, 'finish_reason': reason}]}
            self.wfile.write(f'data: {json.dumps(chunk)}\n\n'.encode())
        self.wfile.write(b'data: [DONE]\n\n')


@contextmanager
def engine(exe, home):
    env = os.environ.copy()
    env.update(HOME=str(home), USERPROFILE=str(home), VOUY_LOCAL_TITLES='1', NO_PROXY='127.0.0.1')
    env.pop('VOUY_HOME', None)
    with subprocess.Popen([exe, 'acp'], env=env, cwd=None if hosted_windows else home, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0)) as proc:
        timer = threading.Timer(45, proc.kill)
        timer.start()

        def call(number, method, params):
            request = {'jsonrpc': '2.0', 'id': number, 'method': method, 'params': params}
            proc.stdin.write((json.dumps(request) + '\n').encode())
            proc.stdin.flush()
            events = []
            for line in proc.stdout:
                msg = json.loads(line)
                if msg.get('id') == number and 'method' not in msg:
                    if 'error' in msg:
                        raise RuntimeError(f"{method}: {msg['error']}")
                    return msg['result'], events
                if msg.get('method') == 'session/update':
                    events.append(msg['params']['update'])
            raise RuntimeError(f'Engine exited or timed out during {method}')

        try:
            result, _ = call(1, 'initialize', {'protocolVersion': 1, 'clientCapabilities': {}})
            assert result['protocolVersion'] == 1
            yield call
        finally:
            timer.cancel()
            proc.kill()
            proc.wait()


def check(exe, home, workspace, port):
    profile = home / '.vouy'
    # On Windows, Python's 0700 creates an explicit OWNER RIGHTS ACL rather
    # than inheriting the profile's user SID like the desktop app does.
    if os.name == 'nt':
        profile.mkdir()
    else:
        profile.mkdir(mode=0o700)
    provider = {'protocol': 'openai-chat-completions', 'base_url': f'http://127.0.0.1:{port}/v1',
                'auth': {'type': 'none'}, 'model_metadata': {'local-model': {}}}
    settings = {'providers': {'local': provider}, 'provider': 'local', 'models': {'local': 'local-model'}}
    (profile / 'settings.json').write_text(json.dumps(settings), encoding='utf-8')
    workspace.mkdir()
    params = {'cwd': str(workspace), 'mcpServers': []}
    with engine(exe, home) as call:
        result, _ = call(2, 'session/new', params)
        sid = result['sessionId']
        for number, text in enumerate(['Check persistence', 'Append another turn'], start=3):
            call(number, 'session/prompt', {'sessionId': sid, 'prompt': [{'type': 'text', 'text': text}]})
    with engine(exe, home) as call:
        _, events = call(2, 'session/load', dict(params, sessionId=sid))
        transcript = ''.join(e.get('content', {}).get('text', '') for e in events)
        assert 'Check persistence' in transcript and 'Append another turn' in transcript, events
        assert transcript.count('saved reply') == 2, events
    print('Desktop session saved and reopened after restart')


if __name__ == '__main__':
    # Use the native profile only on disposable hosted runners. Exclusive mkdir
    # above prevents touching an existing profile even if the environment is wrong.
    port = 11434 if hosted_windows else 0
    with tempfile.TemporaryDirectory() as directory, ThreadingHTTPServer(('127.0.0.1', port), LocalModel) as server:
        home = Path(os.environ['USERPROFILE']) if hosted_windows else Path(directory)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            check(Path(sys.argv[1]).resolve(), home, Path(directory) / 'Test project', server.server_port)
        except Exception:
            if hosted_windows:
                for path in [home / '.vouy', home / '.vouy' / 'settings.json']:
                    subprocess.run(['icacls', str(path)], check=False)
            raise
        finally:
            server.shutdown()
