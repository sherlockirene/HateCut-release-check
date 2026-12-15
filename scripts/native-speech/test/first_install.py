"""Real CLI acceptance on macOS. The blocked case never counts as transcription."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit
import wave

PHRASES = ['这是第一段', '请删掉中间这句', '这是最后一段']


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).digest()


def exercise(root, cli, source, vad_runtime):
    env = {'HOME': str(root), 'TMPDIR': str(root), 'XDG_CONFIG_HOME': str(root / 'config'),
           'PATH': '/usr/bin:/bin', 'LC_ALL': 'en_US.UTF-8'}
    policy = ('(version 1) (allow default) (deny process-exec (regex #"/gh$") '
              '(regex #"^/(usr/local|opt/homebrew|opt/local)/bin/ff(mpeg|probe)$"))')

    def invoke(args, online=False, stdin=None):
        rules = policy if online else policy + '(deny network-outbound (remote ip "*:*"))'
        return subprocess.run(['/usr/bin/sandbox-exec', '-p', rules, *map(str, args)],
                              cwd=root, env=env, input=stdin, capture_output=True, timeout=1200 if online else 90)

    def call(*args, project=None, error=None, online=False):
        options = ['--project', root / (project + '.podedit')] if project else []
        reply = invoke([cli, *options, *args], online)
        require(reply.stdout, 'CLI did not return JSON: ' + args[0])
        payload = json.loads(reply.stdout)
        code = payload.get('error', {}).get('code')
        print(*args[:2], code or 'OK', flush=True)
        require(code == error and payload['ok'] == (error is None)
                and (reply.returncode == 0) == (error is None), 'unexpected CLI result')
        return payload.get('result')

    media = cli.parent / 'PodcastMedia'
    require(all((media / tool).is_file() for tool in ['ffmpeg', 'ffprobe']), 'need the basic media tools beside the CLI')
    initial = call('components', 'list')
    require(not any(row['installed'] for row in initial['models']), 'nonempty component store')
    if not source:
        require(not initial['source'], 'this build already has a component repository')
        call('components', 'setup', error='COMPONENT_UNCONFIGURED')
    else:
        url = urlsplit(source)
        online = url.scheme == 'https' and url.hostname and not (url.username or url.password or
                                                                url.query or url.fragment)
        require(online or (Path(source).is_absolute() and Path(source).is_dir()), 'invalid source')
        call('components', 'setup', '--input', source, online=bool(online))
        active = {r['id'] for r in call('components', 'list')['models'] if r['installed']}
        require(active >= {'runtime', 'sensevoice', 'align', 'vad', 'punctuate'}, 'incomplete setup')

    audio = root / 'new.wav'
    words = []
    frames = 0
    with wave.open(str(audio), 'wb') as output:
        output.setparams((1, 2, 48000, 0, 'NONE', ''))
        for i, phrase in enumerate(PHRASES):
            aiff, pcm = root / f'{i}.aiff', root / f'{i}.pcm'
            invoke(['/usr/bin/say', '-v', 'Tingting', '-r', '140', '-o', aiff, phrase]).check_returncode()
            invoke([media / 'ffmpeg', '-v', 'error', '-i', aiff, '-ac', 1, '-ar', 48000, '-f', 's16le', pcm]).check_returncode()
            chunk = pcm.read_bytes()
            require(any(chunk), 'empty synthetic speech')
            chunk += bytes((-len(chunk)) % 96)
            output.writeframes(chunk)
            start = frames
            frames += len(chunk) // 2
            words.append(dict(id=f'phrase{i}', text=phrase, startUs=start * 1000 // 48, endUs=frames * 1000 // 48))
    original = digest(audio)

    if vad_runtime:
        # Separate from the application's component store. No ASR model or transcript.
        runtime = vad_runtime.resolve(strict=True)
        spoken, silent = root / 'speech16.wav', root / 'silent16.wav'
        invoke([media / 'ffmpeg', '-v', 'error', '-i', audio, '-ar', 16000, spoken]).check_returncode()
        with wave.open(str(silent), 'wb') as silence:
            silence.setparams((1, 2, 16000, 0, 'NONE', ''))
            silence.writeframes(bytes(frames // 3 * 2))
        requests = ''.join(json.dumps(dict(op='vad', audio=str(p))) + '\n' for p in [spoken, silent, spoken])
        answer = invoke([runtime / 'podcast-speech', 'vad', runtime], stdin=requests.encode())
        answer.check_returncode()
        first, empty, repeated = [json.loads(line)['spans'] for line in answer.stdout.splitlines()]
        require(first and first == repeated and empty == [], 'invalid or unstable VAD')
        require(all(0 <= s['startMs'] < s['endMs'] <= frames // 48 for s in first), 'bad VAD time range')
        print('Separate VAD check, spans (speech / silence / repeat):', len(first), len(empty), len(repeated))

    def open_project(name):
        def action(*args, **kwargs):
            return call(*args, project=name, **kwargs)
        action('project', 'create')
        action('asset', 'add', '--input', audio)
        return action

    run = open_project('first')
    run('speech', 'prepare')
    run('speech', 'run', error=None if source else 'SPEECH_CONFIG')
    status, = run('speech', 'status')
    if source:
        for stage in ['transcription', 'alignment', 'punctuation']:
            counts = status[stage]
            require(counts['done'] and not any(counts[s] for s in ['failed', 'queued', 'running', 'cancelled']),
                    'incomplete ' + stage)
            print(stage, 'done:', counts['done'], 'review:', counts['review'])
        require(status['transcribedUs'] == status['transcriptionTotalUs'] > 0, 'incomplete duration')
    else:
        require(status['failed'] and run('document', 'read')['charCount'] == 0, 'expected no transcription')
        print('BLOCKED: no signed component source; testing manual timed transcript separately.')
        run = open_project('manual')
        doc = root / 'known.json'
        doc.write_text(json.dumps(dict(words=words)))
        run('track', 'put-document', '--asset', 'asset-1', '--stream', 0, '--input', doc)

    def text():
        return ''.join(p['text'] for p in run('document', 'read')['paragraphs'])

    def export(name):
        path = root / name
        rev = run('document', 'info')['revision']
        result = run('timeline', 'export', '--base-revision', rev, '--output', path)
        return result['sampleCount'], digest(path)

    before = text()
    require(before.count(PHRASES[1]) == 1, 'expected one recognized target')
    baseline = export('original.wav')
    info = run('document', 'info')
    patch = root / 'edit.json'
    patch.write_text(json.dumps(dict(baseRevision=info['revision'], baseChange=info['change'],
                                     operations=[dict(op='delete', at=dict(quote=PHRASES[1]))])))
    preview = run('document', 'patch', '--input', patch)
    run('document', 'patch', '--input', patch, '--apply-plan', preview['plan'])
    edited = export('edited.wav')
    require(PHRASES[1] not in text() and 0 < edited[0] < frames == baseline[0], 'cut did not shorten audio')
    run('edit', 'undo', '--base-revision', run('document', 'info')['revision'])
    restored = export('restored.wav')
    require(restored == baseline and text() == before and digest(audio) == original, 'undo or input mismatch')
    print('ASR + edit' if source else 'Manual edit only', 'frames:', frames, edited[0], restored[0])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', required=True, type=Path)
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument('--expect-no-source', action='store_true')
    modes.add_argument('--approved-source', help='reviewed anonymous HTTPS base or full signed offline directory')
    parser.add_argument('--vad-runtime', type=Path, help='separate local VAD check using runtime-only.mjs output')
    params = parser.parse_args()
    if params.vad_runtime and params.approved_source:
        parser.error('Use --vad-runtime only with --expect-no-source.')
    with TemporaryDirectory(prefix='first-install-') as tmp:
        exercise(Path(tmp).resolve(), params.cli.resolve(strict=True), params.approved_source, params.vad_runtime)
