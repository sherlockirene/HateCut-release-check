"""The signing worker never installs the app or runs a project package script."""
import base64
from hashlib import sha256, sha512
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
from zipfile import ZipFile

# Exact native CLI from pnpm-lock.yaml, no package manager or lifecycle scripts.
CLI = 'https://registry.npmjs.org/@tauri-apps/cli-darwin-arm64/-/cli-darwin-arm64-2.13.0.tgz'
INTEGRITY = 'xqWG7E1j6HEcU0ZMXIxNP5MqtR3LKfvb+6iH5bvG6e3QgpaEP1Syz/j1fnX7M55Raqi6Rs4FJGTHlsG8C65Mtg=='
ARCHIVE = 'arm64.app.tar.gz'
RUN = 'require(process.argv[1]).run(process.argv.slice(2),"tauri",err=>{if(err)process.exit(1)})'


def require(ok):
    if not ok:
        raise ValueError('signer precondition failed')


def install_cli(folder):
    package = subprocess.check_output(['curl', '--proto', '=https', '--fail', '--silent',
                                       '--show-error', '--retry', '2', CLI])
    require(sha512(package).digest() == base64.b64decode(INTEGRITY))
    with tarfile.open(fileobj=io.BytesIO(package), mode='r:gz') as tar:
        entry = tar.getmember('package/cli.darwin-arm64.node')
        require(entry.isfile())
        (folder/'cli.node').write_bytes(tar.extractfile(entry).read())


def signer(folder, *args, local=False, env=None):
    cli = ['node', '-e', RUN, str(folder/'cli.node')]
    if local:
        cli = ['node', str(Path('node_modules/@tauri-apps/cli/tauri.js').resolve())]
    # Neither the CLI's key-generation output nor its error messages are logs.
    result = subprocess.run([*cli, 'signer', *args], cwd=folder, env=env, timeout=90,
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL)
    require(result.returncode == 0)


def sign(archive, version, **kwargs):
    require(archive.name == ARCHIVE and not archive.is_symlink())
    signer(archive.parent, 'sign', '--app-version', version, ARCHIVE, **kwargs)
    signature = archive.with_suffix('.gz.sig').read_text().strip()
    require(len(signature) < 4096 and re.fullmatch('[A-Za-z0-9+/]+={0,2}', signature))
    return signature


def test_sign(archive, version, local=False):
    # This path has no access to the protected Environment. Only a new fixture
    # under the unique temporary directory may supply the test credential.
    with tempfile.TemporaryDirectory() as d:
        key = Path(d)/'throwaway.key'
        env = {'PATH': os.environ['PATH'], 'HOME': d, 'CI': 'true',
               'TAURI_SIGNING_PRIVATE_KEY_PASSWORD': ''}
        signer(archive.parent, 'generate', '--ci', '-p', '', '-w', str(key), local=local, env=env)
        env['TAURI_SIGNING_PRIVATE_KEY'] = key.read_text().strip()
        return sign(archive, version, local=local, env=env), Path(str(key)+'.pub').read_text().strip()


def fetch_unsigned(folder):
    """Only one exact file from this run. Never extract an archive path."""
    artifact = os.environ['ARTIFACT_ID']
    require(artifact.isdigit())
    repo = os.environ['GITHUB_REPOSITORY']
    path = f'repos/{repo}/actions/artifacts/{artifact}'
    meta = json.loads(subprocess.check_output(['gh', 'api', path]))
    require(meta['name'] == 'unsigned-' + os.environ['GITHUB_RUN_ATTEMPT']
            and str(meta['workflow_run']['id']) == os.environ['GITHUB_RUN_ID']
            and meta['workflow_run']['head_sha'] == os.environ['GITHUB_SHA']
            and not meta['expired'] and 0 < meta['size_in_bytes'] <= 2**28)
    data = subprocess.check_output(['gh', 'api', path+'/zip'])
    require('sha256:'+sha256(data).hexdigest() == meta['digest'])
    with ZipFile(io.BytesIO(data)) as z:
        require(z.namelist() == [ARCHIVE] and 0 < z.getinfo(ARCHIVE).file_size <= 2**28)
        body = z.read(ARCHIVE)
    require(sha256(body).hexdigest() == os.environ['ARCHIVE_SHA'])
    (folder/ARCHIVE).write_bytes(body)
    install_cli(folder)


def main(action):
    os.umask(0o077)
    mode = os.environ.get('HATECUT_RELEASE_CHANNEL')
    require(mode in ('internal', 'public')
            and os.environ.get('HATECUT_REPO_PRIVATE') == ('true' if mode == 'internal' else 'false')
            and os.environ.get('HATECUT_REPO_FORK') == 'false'
            and os.environ.get('GITHUB_ACTIONS') == 'true'
            and os.environ.get('GITHUB_SERVER_URL') == 'https://github.com'
            and re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9-]{0,38}/[A-Za-z0-9_.-]{1,100}', os.environ['GITHUB_REPOSITORY'])
            and os.environ['GITHUB_REPOSITORY_ID'].isdigit()
            and os.environ['GITHUB_EVENT_NAME'] == 'workflow_dispatch'
            and os.environ['GITHUB_SHA'] == os.environ['APPROVED_SHA']
            and os.environ['GITHUB_REF'] == 'refs/tags/v'+os.environ['VERSION']
            and re.fullmatch(r'\d+\.\d+\.\d+', os.environ['VERSION']))
    folder = Path(os.environ['RUNNER_TEMP'])/'isolated-signer'
    if action == 'fetch':
        folder.mkdir()
        fetch_unsigned(folder)
    elif action == 'sign':
        require('GH_TOKEN' not in os.environ and 'TAURI_SIGNING_PRIVATE_KEY' in os.environ)
        archive = folder/ARCHIVE
        require(sha256(archive.read_bytes()).hexdigest() == os.environ['ARCHIVE_SHA'])
        signature = sign(archive, os.environ['VERSION'])
        with open(os.environ['GITHUB_OUTPUT'], 'a') as out:
            print('signature='+signature, file=out)
    else:
        raise ValueError('unknown action')


if __name__ == '__main__':
    main(sys.argv[1])
