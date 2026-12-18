#!/usr/bin/env python3
"""macOS only. Exercise stock Multica on loopback, never the user's daemon or GUI domain."""
import argparse
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import secrets
import shutil
import socket
import subprocess as sp
import sys
import tempfile
import threading
import time
import urllib.request as http
from uuid import UUID

ROOT = Path(__file__).resolve().parents[1]
SERVER = '35b54a3742bb51bdf5ffa688655367ec98044862'  # v0.13.0
CLI = Path('/Applications/Multica.app/Contents/Resources/app.asar.unpacked/resources/bin/multica')
# Use the upstream TestMain router, auth and DB fixtures. No production server or login.
ROUTER = '''package main
import ("testing"; "os"; "encoding/json"; "time")
func TestLocalRestart(t *testing.T) {
    b, err := json.Marshal(map[string]string{"url":testServer.URL,"token":testToken,"ws":testWorkspaceID})
    if err != nil { t.Fatal(err) }
    if err = os.WriteFile("router.tmp", b, 0600); err != nil { t.Fatal(err) }
    if err = os.Rename("router.tmp", "router.json"); err != nil { t.Fatal(err) }
    for i:=0; i<3600; i++ {
        if _,err:=os.Stat("done"); err==nil { return }; time.Sleep(100*time.Millisecond)
    }; t.Fatal("fixture expired")
}
'''


def build_router(d, repo):
    archive = d / 'server.tar'
    sp.run(['git', '-C', repo, 'archive', '-o', archive, SERVER, 'server'], check=True)
    sp.run(['tar', '-xf', archive, '-C', d], check=True)
    server = d / 'server'
    (server / 'cmd/server/local_restart_test.go').write_text(ROUTER)
    sp.run(['go', 'build', '-o', d / 'migrate', './cmd/migrate'], cwd=server, check=True)
    sp.run(['go', 'test', '-c', '-o', d / 'router', './cmd/server'], cwd=server, check=True)


def wait(check, stage, timeout=45):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(.25)
    raise TimeoutError(stage)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(15)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait()


def model(stack, marker, calls):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            data = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            if data['model'] == 'reply' and marker in json.dumps(data['messages']):
                calls.append(data['model'])
            stream = data.get('stream')
            self.send_response(200)
            self.send_header('Content-Type', 'text/event-stream' if stream else 'application/json')
            self.end_headers()
            answer = {'role': 'assistant', 'content': 'fixture-ok'}
            if not stream:
                self.wfile.write(json.dumps({'choices': [{'message': answer, 'finish_reason': 'stop'}]}).encode())
                return
            for delta, finish in [(answer, None), ({}, 'stop')]:
                event = {'choices': [{'index': 0, 'delta': delta, 'finish_reason': finish}]}
                self.wfile.write(f'data: {json.dumps(event)}\n\n'.encode())
            self.wfile.write(b'data: [DONE]\n\n')

    gateway = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=gateway.serve_forever, daemon=True).start()
    stack.callback(gateway.server_close)
    stack.callback(gateway.shutdown)
    return f'http://127.0.0.1:{gateway.server_port}'


def exercise(stack, build, d, args, mode):
    home, sock, work = d / 'home', d / 'socket', d / 'work'
    bin_dir = home / '.local/bin'
    for folder in (sock, work, bin_dir, d / 'bin'):
        folder.mkdir(parents=True)
    # The .app appends these directories, in this order. Never prepend the target.
    search = f"{d}/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin:{bin_dir}"
    if shutil.which('kiro-cli', path=search):
        raise RuntimeError('Conflicting Kiro in Desktop search path; use an isolated Mac')
    env = dict(HOME=str(home), PATH=search, SHELL='/bin/sh', USER='tester', LANG='en_US.UTF-8',
               TMPDIR=str(d), NO_PROXY='127.0.0.1,localhost', DO_NOT_TRACK='1',
               MULTICA_WORKSPACES_ROOT=str(work), TOMCAT__UI__LANGUAGE='en')

    def run(*cmd, cwd=d, check=True):
        result = sp.run(cmd, cwd=cwd, env=env, stdin=sp.DEVNULL, capture_output=True,
                        timeout=120, text=True, check=check)
        return result.stdout.strip()

    def start(name, *cmd, extra=None):
        with (d / name).open('w') as log:
            proc = sp.Popen(cmd, cwd=d, env={**env, **(extra or {})}, stdin=sp.DEVNULL,
                            stdout=log, stderr=sp.STDOUT)
        stack.callback(stop, proc)
        return proc

    assert run(CLI, 'version').startswith('multica 0.16.0 (commit: 122478446')
    marker, calls = secrets.token_hex(12), []
    endpoint = model(stack, marker, calls)
    tomcat = bin_dir / 'tomcat'
    shutil.copy2(args.binary, tomcat)
    version = run(tomcat, 'compat', 'kiro', '--version')
    assert version.startswith('tomcat-compat-kiro ')
    run(tomcat, 'init')
    cfg = home / '.tomcat'
    (cfg / 'assets').mkdir(exist_ok=True)
    (cfg / 'assets/.env').write_text('LOCAL_FIXTURE_KEY=loopback\n')
    (cfg / 'mcp.json').write_text('{"mcpServers":{}}')
    (cfg / 'tomcat.config.toml').write_text(f'''[llm]
default_model="local/reply"
title_model="local/title"
[context]
compaction_model="local/title"
[workspace]
workspace_roots=["{d}"]
[preflight]
auto_install_git=false
auto_install_search_tools=false
''')
    (cfg / 'models.toml').write_text(''.join(f'''[[models]]
id="local/{name}"
model_name="{name}"
provider="local"
api="openai"
api_key_env="LOCAL_FIXTURE_KEY"
base_url="{endpoint}"
capabilities={{tools=true,reasoning=false,vision=false,files=false,web_search=false}}
''' for name in ('title', 'reply')))
    stack.callback(run, tomcat, 'serve', 'stop', check=False)
    pg, data = args.pg, d / 'pg'
    assert '17.' in run(pg / 'pg_config', '--version')
    run(pg / 'initdb', '-D', data, '-U', 'multica', '--auth=trust', '--no-locale', '-E', 'UTF8')
    run(pg / 'pg_ctl', '-D', data, '-l', d / 'pg.log', '-o', f"-h '' -k {sock} -p 34651 -F", '-w', 'start')
    stack.callback(run, pg / 'pg_ctl', '-D', data, '-m', 'fast', '-w', 'stop')
    db = f'postgresql://multica@/postgres?host={sock}&port=34651&sslmode=disable'

    def sql(stmt):
        return run(pg / 'psql', '-X', db, '-v', 'ON_ERROR_STOP=1', '-tAc', stmt)

    assert Path(sql('show data_directory')).resolve() == data
    sql('CREATE EXTENSION vector')
    sp.run([build / 'migrate', 'up'], cwd=build / 'server', env={**env, 'DATABASE_URL': db},
           check=True, capture_output=True, timeout=120)
    router = start('api.log', build / 'router', '-test.run=^TestLocalRestart$', '-test.timeout=7m',
                   extra={'DATABASE_URL': db, 'JWT_SECRET': secrets.token_hex(32)})
    stack.callback((d / 'done').touch)
    wait((d / 'router.json').exists, 'test router', 25)
    info = json.loads((d / 'router.json').read_text())
    assert router.poll() is None and info['url'].startswith('http://127.0.0.1:')
    ws, token = str(UUID(info['ws'])), info['token']
    assert sql(f"UPDATE member SET role='member' WHERE workspace_id='{ws}' RETURNING role").splitlines()[0] == 'member'

    def api(path, payload=None):
        body = json.dumps(payload).encode() if payload is not None else None
        req = http.Request(info['url'] + '/api/' + path, data=body, headers={
            'Authorization': 'Bearer ' + token, 'X-Workspace-ID': ws, 'Content-Type': 'application/json'})
        with http.build_opener(http.ProxyHandler({})).open(req, timeout=10) as response:
            return json.loads(response.read())

    token = api('tokens', {'name': 'isolated', 'expires_in_days': 1})['token']
    profile = 'restart-' + secrets.token_hex(8)
    with socket.socket() as s:
        s.bind(('127.0.0.1', 19515 + sum(profile.encode()) % 1000))
    folder = home / '.multica/profiles' / profile
    folder.mkdir(parents=True)
    (folder / 'config.json').write_text(json.dumps(dict(server_url=info['url'], app_url=info['url'],
                                                      token=token, workspace_id=ws, workspaces_root=str(work))))
    # Keep the daemon online without Kiro. No tasks are assigned to this provider.
    other = d / 'bin/codex'
    other.write_text('#!/bin/sh\n[ "$1" = --version ] || exit 1\necho "codex-cli 0.150.0"\n')
    other.chmod(0o755)
    env.update(MULTICA_LAUNCHED_BY='desktop', LOG_LEVEL='debug')
    command = [CLI, 'daemon', 'start', '--foreground', '--no-auto-update', '--no-auto-reload', '--profile', profile]
    old = cfg / 'integrations/multica/kiro-acp'
    old.parent.mkdir(parents=True, exist_ok=True)
    old.write_text(f'#!/bin/sh\nexec \'{tomcat}\' compat kiro "$@"\n')  # prior release
    old.chmod(0o755)
    daemon = start('old.log', *command, extra={'MULTICA_KIRO_PATH': str(old)})

    def runtimes():
        if daemon.poll() is not None:
            raise RuntimeError(f'disposable daemon exited: {daemon.returncode}')
        rows = [r for r in api('runtimes?owner=me') if not r.get('profile_id')]
        assert len({r['provider'] for r in rows}) == len(rows), 'duplicate built-in runtime'
        return {r['provider']: r for r in rows}

    def online(provider):
        row = runtimes().get(provider)
        return row if row and row['status'] == 'online' else None

    kiro = wait(lambda: online('kiro'), 'original Kiro')
    rid, did = str(UUID(kiro['id'])), kiro['daemon_id']
    agent = api('agents', dict(name='fixture', instructions='Answer fixture-ok', runtime_id=rid,
                               model='local/reply', custom_args=['--mode=chat'], visibility='private'))
    aid = str(UUID(agent['id']))
    chat = str(UUID(api('chat/sessions', {'agent_id': aid, 'title': 'restart'})['id']))
    journal = folder / 'daemon.log'

    def launch(name):
        offset = journal.stat().st_size if journal.exists() else 0
        proc = start(name, *command)

        def logs():
            if journal.exists():
                with journal.open('rb') as log:
                    log.seek(offset)
                    return log.read().decode(errors='replace')
            return (d / name).read_text(errors='replace')

        return proc, logs

    stop(daemon)
    daemon, logs = launch('missing.log')
    assert wait(lambda: online('codex'), 'other provider')['daemon_id'] == did
    failed = runtimes()['kiro']
    assert (failed['id'], failed['daemon_id'], failed['status']) == (rid, did, 'offline')
    sent = api(f'chat/sessions/{chat}/messages', {'content': marker})
    task, message = str(UUID(sent['task_id'])), str(UUID(sent['message_id']))

    def state():
        return sql(f"""SELECT status, dispatched_at IS NOT NULL, started_at IS NOT NULL
            FROM agent_task_queue WHERE id='{task}' AND agent_id='{aid}' AND runtime_id='{rid}'
            AND chat_session_id='{chat}'""")

    assert state() == 'queued|f|f' and not calls
    print(f'Reproduced: pid={daemon.pid} daemon={did[:8]} codex=online kiro={rid[:8]} offline '
          f'chat={chat[-8:]} message={message[-8:]} task={task[-8:]} queued, not dispatched', flush=True)
    if mode == 'reproduce':
        return

    def restart():
        nonlocal daemon, logs
        prior = daemon.pid
        stop(daemon)
        wait(lambda: any(r['id'] == rid and r['status'] == 'offline' for r in api('runtimes?owner=me')),
             'old Kiro still online before restart', 10)
        daemon, logs = launch('restart.log')
        assert daemon.pid != prior

    def registered(first):
        row = wait(lambda: online('kiro'), 'Kiro registration', 45 if first else 150)
        assert (row['id'], row['daemon_id'], row['workspace_id']) == (rid, did, ws)
        assert row['metadata']['version'] in (version, version.split()[-1])
        def registration_log():
            text = logs()
            return text if any('registered runtime' in line and rid in line for line in text.splitlines()) else None

        recorded = wait(registration_log, 'registration log', 8)
        if first:
            assert recorded.count('register response') == 1, 'expected first registration'
            assert any('registered runtime' in line and rid in line and 'kiro' in line
                       for line in recorded.splitlines()), 'missing original runtime in first response'
        probes = [line for line in recorded.splitlines() if 'agent version detected' in line and 'name=kiro' in line]
        assert probes and str(bin_dir / 'kiro-cli') in probes[0] and version in probes[0], 'unexpected executable'
        print(f'{mode}: pid={daemon.pid} kiro={rid[:8]} online via kiro-cli ({version})', flush=True)

    def finished():
        status = state()
        if status.startswith(('failed', 'aborted', 'cancelled')):
            raise RuntimeError(f'chat ended early: {status}, model calls={len(calls)}')
        return status == 'completed|t|t'

    def exactly_once():
        assert calls == ['reply'], f'matching model requests: {len(calls)}'
        assert sql(f"SELECT count(*) FROM agent_task_queue WHERE chat_session_id='{chat}'") == '1'
        counts = sql(f"""SELECT count(*) FILTER (WHERE role='user' AND id='{message}'),
            count(*) FILTER (WHERE role='assistant'),
            count(*) FILTER (WHERE role='assistant' AND task_id='{task}' AND content::text LIKE '%fixture-ok%')
            FROM chat_message WHERE chat_session_id='{chat}'""")
        assert counts == '1|1|1', f'message/reply counts: {counts}'
        assert finished() and api('agents/' + aid)['runtime_id'] == rid

    (home / '.multica-restart-fixture').touch()
    sp.run([args.driver, '--ignored', 'install_multica_restart_fixture'], cwd=ROOT,
           env={**env, 'TOMCAT_MULTICA_FIXTURE_HOME': str(home)}, check=True, timeout=30)
    assert (bin_dir / 'kiro-cli').read_bytes() == old.read_bytes()
    assert state() == 'queued|f|f' and not calls, 'runtime recovered before the measured step'
    started = time.monotonic()
    if mode == 'restart':
        restart()
    registered(mode == 'restart')
    wait(finished, 'original chat task completion', 65)
    exactly_once()
    print(f'{mode}: task={task[-8:]} completed after {time.monotonic()-started:.1f}s', flush=True)
    restart()
    registered(True)
    exactly_once()
    print(f'PASS {mode}: same agent, runtime, chat and task, one request and one reply', flush=True)


def main():
    if not __debug__ or sys.platform != 'darwin':
        raise SystemExit('Run on macOS with Python assertions enabled')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repo', type=Path, required=True, help='Multica git checkout with v0.13.0 objects')
    parser.add_argument('--pg', type=Path, default=Path('/Applications/Postgres.app/Contents/Versions/17/bin'))
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/debug/tomcat')
    parser.add_argument('--mode', choices=['both', 'restart', 'rediscover', 'reproduce'], default='both')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='mt-', dir='/tmp') as temp:
        build = Path(temp).resolve()
        if args.mode != 'reproduce':
            result = sp.run(['cargo', 'test', '--locked', '--lib', '--no-run', '--message-format=json'],
                            cwd=ROOT, check=True, stdout=sp.PIPE, text=True)
            artifacts = [json.loads(line) for line in result.stdout.splitlines()]
            args.driver, = [a['executable'] for a in artifacts if a.get('executable') and a['target']['name'] == 'tomcat']
        build_router(build, args.repo.resolve())
        for mode in (['restart', 'rediscover'] if args.mode == 'both' else [args.mode]):
            with ExitStack() as stack:
                d = build / mode
                d.mkdir()
                exercise(stack, build, d, args, mode)


if __name__ == '__main__':
    main()
