import json
import os
import base64
import unittest
import zipfile
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import ci_arm_release as ci

PRODUCT = json.loads(Path('src-tauri/tauri.conf.json').read_text())['productName']
V = '0.1.12'
TAG = 'v' + V
SHA = 'a' * 40
REPO = {'id': 717, 'full_name': 'example/desktop-a', 'private': True, 'fork': False, 'default_branch': 'main'}
RUN = dict(id=12, head_branch=TAG, head_sha=SHA, head_repository=REPO, event='push',
           conclusion='success', status='completed', path='.github/workflows/arm64.yml')


class Gates(unittest.TestCase):
    def setUp(self):
        env = patch.dict('os.environ', GITHUB_REPOSITORY=REPO['full_name'], GITHUB_REPOSITORY_ID='717',
                         GITHUB_SERVER_URL='https://github.com', GITHUB_ACTIONS='true',
                         HATECUT_RELEASE_CHANNEL='internal', HATECUT_REPO_PRIVATE='true',
                         HATECUT_REPO_FORK='false', HATECUT_COMPONENT_REPOSITORY='', HATECUT_OSS_BUCKET='')
        env.start()
        self.addCleanup(env.stop)

    def test_tag_binding_is_explicit_and_public_key_is_required(self):
        from release_channel import validate
        old = ci.channel.metadata()
        fixture = base64.b64encode(b'untrusted comment: test\n'+base64.b64encode(b'Ed'+b'x'*40)+b'\n').decode()
        with patch.dict(os.environ, GITHUB_EVENT_NAME='push', GITHUB_REF='refs/tags/'+TAG,
                        GITHUB_REPOSITORY='sample/other-desktop', HATECUT_REPO_PRIVATE='false',
                        HATECUT_RELEASE_CHANNEL='public', HATECUT_UPDATER_PUBLIC_KEY=fixture):
            new = validate('push')
            self.assertEqual(new['repository'], 'sample/other-desktop')
            self.assertNotEqual(new['publicKeySha256'], old['publicKeySha256'])
            ci.verify_manifest(dict(sourceSha=SHA, arch='arm64', version=V, identifier=ci.ID,
                                    signing='ad-hoc', ffmpeg='8.1.4', dmg=ci.source_name(V),
                                    sha256=ci.sha(b'app'), distribution=new), V, SHA, b'app')
            for bad in [dict(GITHUB_EVENT_NAME='pull_request'), dict(GITHUB_REF='refs/heads/main'),
                        dict(HATECUT_RELEASE_CHANNEL=''), dict(HATECUT_REPO_PRIVATE='true'),
                        dict(HATECUT_REPO_FORK='true'), dict(GITHUB_REPOSITORY='example/../bad'),
                        dict(HATECUT_UPDATER_PUBLIC_KEY=''), dict(HATECUT_UPDATER_PUBLIC_KEY='bad'),
                        dict(HATECUT_COMPONENT_REPOSITORY='custom@evil/invalid')]:
                with patch.dict(os.environ, bad), self.assertRaises(ValueError):
                    validate('push')

    def test_embedded_api_asset_and_component_bindings(self):
        repo = ci.channel.repository()
        binary = b'\0'.join(value.encode() for value in [
            ci.channel.verification_key(), f'https://api.github.com/repos/{repo}/releases',
            f'https://github.com/{repo}/releases/download/'])
        ci.verify_embedded_channel(binary)
        for marker in (b'api.github.com/', b'/releases/download/'):
            with self.assertRaises(ValueError):
                ci.verify_embedded_channel(binary.replace(marker, b'/other/'))
        with patch.dict(os.environ, GITHUB_REPOSITORY='other/desktop'), self.assertRaises(ValueError):
            ci.verify_embedded_channel(binary)
        with patch.dict(os.environ, HATECUT_COMPONENT_REPOSITORY='models/approved'):
            with self.assertRaises(ValueError):
                ci.verify_embedded_channel(binary)
            ci.verify_embedded_channel(binary+b'https://github.com/models/approved/releases/download/v0.1.8-beta.1')

    def test_misbound_approved_tag_is_not_publishable(self):
        for bad in [dict(fork=True), dict(id=1234), dict(full_name='another/account')]:
            with self.assertRaises(ValueError):
                ci.validate_run(dict(REPO, **bad), RUN, SHA, SHA, 'refs/tags/'+TAG, SHA, SHA, True)

    def test_only_verified_build_and_exact_approved_tag(self):
        def check(run=RUN, repo=REPO, approval=SHA, ref='refs/tags/'+TAG, current=SHA):
            return ci.validate_run(repo, run, SHA, current, ref, SHA, approval, True)
        self.assertEqual(check(), V)
        for change in [dict(head_sha='b'*40), dict(head_branch='v0.1.12-beta.1'),
                       dict(path='other.yml'), dict(event='pull_request'),
                       dict(conclusion='failure'), dict(head_repository={'id': 999})]:
            with self.assertRaises(ValueError):
                check(dict(RUN, **change))
        for change in [dict(repo=dict(REPO, private=False)), dict(approval=''),
                       dict(current='b'*40), dict(ref='refs/heads/main')]:
            with self.assertRaises(ValueError):
                check(**change)

    def test_preview_from_main_only(self):
        self.assertEqual(ci.validate_run(REPO, RUN, SHA, 'b'*40, 'refs/heads/main',
                                         'b'*40, '', False), V)
        with self.assertRaises(ValueError):
            ci.validate_run(REPO, RUN, SHA, SHA, 'refs/tags/'+TAG, SHA, '', False)

    def test_never_downgrade_or_replace_draft(self):
        ci.fresh(TAG, [dict(tag_name='v0.1.9')])
        for release in [dict(tag_name=TAG), dict(tag_name=TAG, draft=True),
                        dict(tag_name='v0.1.15')]:
            with self.assertRaises(ValueError):
                ci.fresh(TAG, [release])

    def test_bad_arch_version_build_and_dmg(self):
        name = ci.source_name(V)
        self.assertEqual(name, f'{PRODUCT}-{V}-arm64.dmg')
        manifest = dict(distribution=ci.channel.metadata(), sourceSha=SHA, arch='arm64', version=V, identifier=ci.ID,
                        dmg=name, signing='ad-hoc', ffmpeg='8.1.4', sha256=ci.sha(b'app'))
        ci.verify_manifest(manifest, V, SHA, b'app')
        for change in [dict(distribution=dict(ci.channel.metadata(),repository='other/repo')), dict(sourceSha='c'*40), dict(arch='x64'), dict(version='0.1.13'),
                       dict(sha256=ci.sha(b'tampered')), dict(dmg='../wrong.dmg')]:
            with self.assertRaises(ValueError):
                ci.verify_manifest(dict(manifest, **change), V, SHA, b'app')

    def test_missing_or_unexpected_file_never_extracted(self):
        for names in [['other'], ['sample', '../sample']]:
            body = BytesIO()
            with zipfile.ZipFile(body, 'w') as z:
                for name in names:
                    z.writestr(name, b'x')
            with self.assertRaises(ValueError):
                ci.zip_members(body.getvalue(), {'sample'})

    def test_draft_needs_exact_names_sizes_and_server_digests(self):
        files = {'x': b'app', 'y': b'archive'}
        assets = [dict(name=k, size=len(v), state='uploaded', digest='sha256:'+ci.sha(v))
                  for k, v in files.items()]
        ci.verify_assets(assets, files)
        for change in [assets[:1], [*assets, assets[0]],
                       [assets[0], dict(assets[1], state='starter')],
                       [assets[0], dict(assets[1], digest='sha256:'+'0'*64)]]:
            with self.assertRaises(ValueError):
                ci.verify_assets(change, files)

    def test_throwaway_key_proves_archive_wiring(self):
        from ci_sign import test_sign
        with TemporaryDirectory() as folder:
            archive = Path(folder)/ci.ARCHIVE
            archive.write_bytes(b'synthetic update body')
            sig, pub = test_sign(archive, V, local=True)
            ci.verify_signature(archive, V, sig, pub)
            # A public release configured with this fresh public key accepts the same bytes.
            with patch.dict(os.environ, HATECUT_RELEASE_CHANNEL='public', HATECUT_REPO_PRIVATE='false',
                            HATECUT_UPDATER_PUBLIC_KEY=pub, GITHUB_REPOSITORY='studio-b/cut'):
                ci.verify_signature(archive, V, sig)
                files = {name: name.encode() for name in
                         [f'podcast-desktop-{V}-arm64.dmg', ci.MEDIA, ci.BUILD]}
                asset = ci.assemble(Path(folder), V, files, sig)
                self.assertEqual(asset, f'podcast-update-{V}-arm64.zip')
                self.assertEqual(len(files), 5)
                with patch.object(ci.subprocess, 'check_output', return_value=b'[]') as api:
                    ci.gh('/releases')
                    self.assertEqual(api.call_args[0][0][-1], 'repos/studio-b/cut/releases')
            app_zip = ci.signed_zip(archive, sig)
            members = ci.zip_members(app_zip, {'update-arm64/'+ci.ARCHIVE,
                                               'update-arm64/'+ci.ARCHIVE+'.sig'})
            self.assertEqual(members['update-arm64/'+ci.ARCHIVE], archive.read_bytes())

    def test_preview_has_no_release_mutation(self):
        with patch.dict('os.environ', PUBLISH='false'), patch.object(ci, 'gh') as api:
            with self.assertRaises(ValueError):
                ci.publish(None, V, SHA, {}, 'update')
            api.assert_not_called()

    def test_mocked_upload_only_promotes_when_all_five_match(self):
        self.check_upload(REPO)
        public = dict(REPO, full_name='studio-b/cut', id=900, private=False)
        with patch.dict(os.environ, GITHUB_REPOSITORY=public['full_name'], GITHUB_REPOSITORY_ID='900',
                        HATECUT_RELEASE_CHANNEL='public', HATECUT_REPO_PRIVATE='false'):
            self.check_upload(public)

    def check_upload(self, destination):
        files = {name: name.encode() for name in
                 ['package.dmg', ci.MEDIA, ci.BUILD, 'SHA256SUMS.txt', 'update.zip']}
        for damaged in (False, True):
            assets, changes = [], []
            release = dict(id=115, target_commitish=SHA, tag_name=TAG, draft=True,
                           prerelease=False, assets=assets)

            def api(path, method='GET', payload=None, pages=False):
                if method == 'POST':
                    self.assertEqual(path, '/releases')
                    self.assertTrue(payload['draft'])
                    self.assertEqual(payload['name'], f'{PRODUCT} {V}（Apple Silicon）')
                    changes.append('draft')
                if method == 'PATCH':
                    self.assertEqual(path, '/releases/115')
                    self.assertFalse(payload['draft'])
                    self.assertEqual(len(assets), 5)
                    changes.append('live')
                    release.update(payload)
                if path.startswith('/git/ref/'):
                    return {'object': {'sha': SHA}}
                if pages:
                    return [[release]]
                return release if path else destination

            def upload(args, check):
                self.assertTrue(check)
                self.assertNotIn('--clobber', args)
                self.assertEqual(args[:4], ['gh', 'release', 'upload', TAG])
                self.assertEqual(args[4:6], ['--repo', os.environ['GITHUB_REPOSITORY']])
                path = Path(args[-1])
                body = path.read_bytes()
                checksum = 'bad' if damaged and len(assets) == 4 else ci.sha(body)
                assets.append(dict(name=path.name, size=len(body), digest='sha256:'+checksum,
                                   state='uploaded'))

            with TemporaryDirectory() as folder, patch.dict(
                    'os.environ', PUBLISH='true', GITHUB_REF='refs/tags/'+TAG, APPROVED_SHA=SHA
            ), patch.object(ci, 'gh', side_effect=api), patch.object(
                    ci, 'provenance', return_value=(V, SHA)
            ), patch.object(ci.subprocess, 'run', side_effect=upload), patch('builtins.print'):
                if damaged:
                    with self.assertRaises(ValueError):
                        ci.publish(Path(folder), V, SHA, files, 'update.zip')
                else:
                    ci.publish(Path(folder), V, SHA, files, 'update.zip')
            self.assertEqual(changes, ['draft'] if damaged else ['draft', 'live'])
            self.assertEqual(assets[-1]['name'], 'update.zip')

    def test_workflow_is_dispatch_only_and_production_steps_isolated(self):
        workflow = Path('.github/workflows/arm64-signing.yml').read_text()
        self.assertIn('workflow_dispatch:', workflow)
        self.assertNotIn('push:', workflow)
        self.assertIn('default: false', workflow)
        self.assertEqual(workflow.count('environment: release-signing'), 1)
        self.assertEqual(workflow.count('secrets.TAURI_SIGNING_PRIVATE_KEY '), 1)
        check, tail = workflow.split('\n  sign:\n')
        sign, publish = tail.split('\n  publish:\n')
        self.assertNotIn('secrets.', check+publish)
        self.assertNotIn('contents: write', check+sign)
        self.assertIn('contents: write', publish)
        for job in [sign, publish]:
            self.assertIn('inputs.publish', job)
            self.assertIn("github.ref_type == 'tag'", job)
        self.assertNotIn('--clobber', workflow)
        for text in (workflow, Path('.github/workflows/arm64.yml').read_text()):
            self.assertNotIn('pull_request_target', text)
            self.assertIn('github.event.repository.fork == false', text)
            self.assertIn('vars.HATECUT_RELEASE_CHANNEL', text)
            self.assertIn('vars.HATECUT_UPDATER_PUBLIC_KEY', text)
            self.assertNotIn('GITHUB_REPOSITORY:', text)
        self.assertIn('scripts/release_channel.py', Path('.github/workflows/arm64.yml').read_text())


if __name__ == '__main__':
    unittest.main()
