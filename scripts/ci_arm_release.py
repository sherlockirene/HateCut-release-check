"""Authenticated GitHub ARM64 source -> deterministic update -> new release draft."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
import zipfile

from ci_sign import ARCHIVE, install_cli, test_sign
from release_archive import archive
import release_channel as channel

ID = 'com.podcasteditor.desktop'
PRODUCT = json.loads((Path(__file__).resolve().parents[1] / 'src-tauri' / 'tauri.conf.json')
                     .read_text(encoding='utf-8'))['productName']
BUILD = 'build-media-mac.sh'
MEDIA = 'ffmpeg-8.1.4.tar.xz'
MEDIA_SHA = '8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac'
LIMIT = 2**28
TAG = re.compile(r'v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)')


def require(ok, label):
    if not ok:
        raise ValueError('release check failed: '+label)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def source_name(v):
    return f'{PRODUCT}-{v}-arm64.dmg'


def validate_run(repo, run, tag_sha, main_sha, ref, event_sha, approval, live):
    require(repo['private'] == channel.internal() and repo['full_name'] == channel.repository()
            and str(repo['id']) == os.environ['GITHUB_REPOSITORY_ID'] and not repo['fork']
            and repo['default_branch'] == 'main', 'release repository')
    tag = run['head_branch']
    require(TAG.fullmatch(tag) and run['head_repository']['id'] == repo['id']
            and run['event'] == 'push' and run['path'] == '.github/workflows/arm64.yml'
            and run['status'] == 'completed' and run['conclusion'] == 'success'
            and run['head_sha'] == tag_sha, 'tag build provenance')
    require(main_sha == event_sha, 'workflow commit must be current main')
    if live:
        require(ref == 'refs/tags/'+tag and tag_sha == event_sha == approval, 'exact signed ref')
    else:
        require(ref == 'refs/heads/main' and not approval, 'preview from main only')
    return tag[1:]


def fresh(tag, releases):
    def semver(name):
        return tuple(map(int, name[1:].split('.')))
    require(TAG.fullmatch(tag), 'stable version')
    for item in releases:
        other = item['tag_name']
        if TAG.fullmatch(other):
            require(semver(tag) > semver(other), 'duplicate, draft or downgrade')


def verify_manifest(m, v, source, dmg):
    fields = dict(arch='arm64', version=v, sourceSha=source, identifier=ID, signing='ad-hoc',
                  distribution=channel.metadata(),
                  ffmpeg='8.1.4', dmg=source_name(v), sha256=sha(dmg))
    require(all(m.get(k) == val for k, val in fields.items()), 'DMG and build manifest')


def zip_members(data, allowed):
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        require(len(z.namelist()) == len(allowed) and set(z.namelist()) == allowed
                and sum(e.file_size for e in z.infolist()) <= LIMIT
                and all(e.file_size > 0 for e in z.infolist()), 'ZIP allowlist and size')
        return {name: z.read(name) for name in allowed}


def gh(endpoint, method='GET', payload=None, raw=False, pages=False):
    args = ['gh', 'api', '--hostname', 'github.com', '-X', method, 'repos/'+channel.repository()+endpoint]
    if pages:
        args.extend(['--paginate', '--slurp'])
    if payload is not None:
        args.extend(['--input', '-'])
    body = subprocess.check_output(args, input=json.dumps(payload).encode() if payload else None)
    return body if raw else json.loads(body)


def provenance(live):
    env = os.environ
    channel.validate('workflow_dispatch')
    require(env['GITHUB_EVENT_NAME'] == 'workflow_dispatch'
            and re.fullmatch('[1-9][0-9]{0,19}', env['BUILD_RUN']), 'manual dispatch')
    run = gh('/actions/runs/'+env['BUILD_RUN'])
    tag = run['head_branch']
    require(TAG.fullmatch(tag) and str(run['id']) == env['BUILD_RUN'], 'stable build')
    commit = gh('/git/ref/tags/'+tag)['object']['sha']
    current = gh('/git/ref/heads/main')['object']['sha']
    v = validate_run(gh(''), run, commit, current, env['GITHUB_REF'], env['GITHUB_SHA'],
                     env.get('APPROVED_SHA', ''), live)
    tree = gh('/git/commits/'+commit)['tree']['sha']
    if live:
        require(subprocess.check_output(['git', 'rev-parse', 'HEAD^{tree}']).decode().strip() == tree
                and json.loads(Path('package.json').read_text())['version'] == v, 'approved tree')
        releases = gh('/releases?per_page=100', pages=True)
        fresh(tag, [r for page in releases for r in page])
    print(f'Checked ARM64 build {run["id"]}, {tag}, source {commit}, tree {tree}', flush=True)
    return v, commit


def fetch(v, commit):
    listing = gh('/actions/runs/'+os.environ['BUILD_RUN']+'/artifacts')
    require(listing['total_count'] == 1, 'single ARM artifact')
    asset = listing['artifacts'][0]
    require(asset['name'] == f'podcast-desktop-v{v}-arm64' and not asset['expired']
            and asset['workflow_run']['head_sha'] == commit
            and 0 < asset['size_in_bytes'] <= LIMIT, 'artifact identity')
    data = gh(f'/actions/artifacts/{asset["id"]}/zip', raw=True)
    require('sha256:'+sha(data) == asset['digest'], 'Actions artifact digest')
    names = [source_name(v), BUILD, MEDIA, 'manifest.json', 'checksums.txt']
    base = f'{v}/arm64/'
    members = zip_members(data, {base+name for name in names})
    dmg, script, ffmpeg, manifest, checks = [members[base+x] for x in names]
    verify_manifest(json.loads(manifest), v, commit, dmg)
    require(checks.decode().strip() == sha(dmg)+'  '+source_name(v)
            and sha(ffmpeg) == MEDIA_SHA and script == Path('scripts', BUILD).read_bytes(),
            'DMG checksum and media provenance')
    return {f'podcast-desktop-{v}-arm64.dmg': dmg, BUILD: script, MEDIA: ffmpeg}


def verify_embedded_channel(binary):
    repo = channel.repository()
    expected = [channel.verification_key(), f'https://api.github.com/repos/{repo}/releases',
                f'https://github.com/{repo}/releases/download/']
    source = os.environ.get('HATECUT_COMPONENT_REPOSITORY')
    if source:
        expected.append(f'https://github.com/{source}/releases/download/v0.1.8-beta.1')
    require(all(value.encode() in binary for value in expected), 'embedded key and release origins')


def archive_app(dmg, v, target):
    """Never execute the mounted application or its binaries."""
    with TemporaryDirectory() as path:
        subprocess.run(['hdiutil', 'attach', '-nobrowse', '-readonly', '-mountpoint', path, dmg],
                       check=True, stdout=subprocess.DEVNULL)
        try:
            apps = list(Path(path).glob('*.app'))
            require(len(apps) == 1 and not apps[0].is_symlink(), 'one application')
            app = apps[0]
            subprocess.run(['codesign', '--verify', '--deep', '--strict', app], check=True)
            for field, expected in [('CFBundleIdentifier', ID), ('CFBundleShortVersionString', v)]:
                value = subprocess.check_output(['plutil', '-extract', field, 'raw', '-o', '-',
                                                 app/'Contents/Info.plist']).decode().strip()
                require(value == expected, 'application '+field)
            binaries = app/'Contents/MacOS'
            for exe in ['podcast-desktop', 'podcastctl', 'PodcastMedia/ffmpeg', 'PodcastMedia/ffprobe']:
                arch = subprocess.check_output(['lipo', '-archs', binaries/exe]).strip()
                require(arch == b'arm64', 'binary architecture')
            for exe in ('podcast-desktop', 'podcastctl'):
                verify_embedded_channel((binaries/exe).read_bytes())
            archive(app, target)
            require(0 < target.stat().st_size < LIMIT, 'update archive size')
        finally:
            subprocess.run(['hdiutil', 'detach', path], check=True, stdout=subprocess.DEVNULL)


def verify_signature(file, v, sig, trial_pub=None):
    env = {'PATH': os.environ['PATH']}
    subprocess.run(['node', 'scripts/verify-ci-update.mjs', str(file), v], check=True, env=env,
                   input=json.dumps(dict(signature=sig, trial=trial_pub, publicKey=channel.verification_key())).encode())


def signed_zip(file, sig):
    out = io.BytesIO()
    members = {'update-arm64/'+ARCHIVE: file.read_bytes(),
               'update-arm64/'+ARCHIVE+'.sig': sig.encode()}
    with zipfile.ZipFile(out, 'w', compression=zipfile.ZIP_STORED) as z:
        for name, data in members.items():
            z.writestr(zipfile.ZipInfo(name), data)
    data = out.getvalue()
    require(0 < len(data) <= LIMIT and zip_members(data, set(members)) == members, 'update ZIP')
    return data


def verify_assets(assets, files):
    require(len(assets) == len(files) and {a['name'] for a in assets} == set(files),
            'complete assets')
    for a in assets:
        body = files[a['name']]
        require(a['state'] == 'uploaded' and a['size'] == len(body)
                and a['digest'] == 'sha256:'+sha(body), 'server asset digest')


def assemble(folder, v, files, sig, trial=None):
    target = folder/ARCHIVE
    verify_signature(target, v, sig, trial)
    update = f'podcast-update-{v}-arm64.zip'
    files[update] = signed_zip(target, sig)
    sums = ''.join(f'{sha(files[n])}  {n}\n' for n in sorted(files))
    files['SHA256SUMS.txt'] = sums.encode()
    require(set(files) == {f'podcast-desktop-{v}-arm64.dmg', MEDIA, BUILD,
                           'SHA256SUMS.txt', update}, 'complete ARM64 asset set')
    return update


def publish(folder, v, commit, files, update):
    # No mutation is possible on the preview path, not even a draft.
    require(os.environ['PUBLISH'] == 'true' and os.environ['GITHUB_REF'] == 'refs/tags/v'+v
            and commit == os.environ['APPROVED_SHA'], 'authorization')
    notes = json.loads(Path('scripts/release-notes.json').read_text()).get(v)
    require(isinstance(notes, list) and 1 <= len(notes) <= 7 and all(
        isinstance(line, str) and 0 < len(line) <= 220 and '\n' not in line for line in notes),
        'release notes for this version')
    body = '\n'.join('- '+line for line in notes)+'\n- 本次发布提供 Apple Silicon 版。\n'
    tag = 'v'+v
    require(provenance(True) == (v, commit), 'source immediately before draft')
    rel = gh('/releases', 'POST', dict(tag_name=tag, target_commitish=commit,
                                      name=f'{PRODUCT} {v}（Apple Silicon）', body=body,
                                      draft=True, prerelease=False))
    url = f'/releases/{rel["id"]}'

    def draft():
        current = gh(url)
        require(current['tag_name'] == tag and current['draft'] and not current['prerelease']
                and current['target_commitish'] == commit, 'same release draft')
        return current['assets']

    require(not draft(), 'empty new draft')
    uploaded = {}
    for name in [n for n in files if n != update]+[update]:
        path = folder/name
        path.write_bytes(files[name])
        subprocess.run(['gh', 'release', 'upload', tag, '--repo', channel.repository(), str(path)], check=True)
        uploaded[name] = files[name]
        verify_assets(draft(), uploaded)
    target = gh('')
    require(target['private'] == channel.internal() and target['full_name'] == channel.repository()
            and str(target['id']) == os.environ['GITHUB_REPOSITORY_ID'] and not target['fork']
            and gh('/git/ref/tags/'+tag)['object']['sha'] == commit
            and gh('/git/ref/heads/main')['object']['sha'] == commit, 'unchanged repository target')
    fresh(tag, [r for page in gh('/releases?per_page=100', pages=True) for r in page
                if r['id'] != rel['id']])
    verify_assets(draft(), files)
    gh(url, 'PATCH', dict(draft=False, prerelease=False, make_latest='true'))
    latest = gh('/releases/latest')
    require(latest['id'] == rel['id'] and latest['tag_name'] == tag and
            not latest['draft'] and not latest['prerelease'], 'stable release')
    verify_assets(latest['assets'], files)
    print('Published verified stable release', tag)


def run(action):
    os.umask(0o077)
    env = os.environ
    require(env['PUBLISH'] in ('true', 'false') and action in ('prepare', 'publish'), 'mode')
    live = env['PUBLISH'] == 'true'
    require(live or action == 'prepare', 'dry run cannot publish')
    v, commit = provenance(live)
    files = fetch(v, commit)
    with TemporaryDirectory(dir=env['RUNNER_TEMP']) as d:
        folder = Path(d)
        dmg = folder/'verified.dmg'
        dmg.write_bytes(next(iter(files.values())))
        target = folder/ARCHIVE
        archive_app(dmg, v, target)
        digest = sha(target.read_bytes())
        if not live:
            install_cli(folder)
            sig, pub = test_sign(target, v)
            assemble(folder, v, files, sig, pub)
            print('Preview only: verified five assets, no release or upload.', sorted(files))
        elif action == 'prepare':
            target.rename(Path(env['RUNNER_TEMP'])/ARCHIVE)
            with open(env['GITHUB_OUTPUT'], 'a') as out:
                print('version='+v, 'sha='+digest, sep='\n', file=out)
        else:
            require(digest == env['ARCHIVE_SHA'], 'same archive after isolated signing')
            update = assemble(folder, v, files, env['SIGNATURE'])
            publish(folder, v, commit, files, update)


if __name__ == '__main__':
    run(sys.argv[1])
