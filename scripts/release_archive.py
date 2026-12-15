"""Reproduce the same signed update from a read-only application bundle."""
import gzip
import sys
import tarfile
from pathlib import Path


def archive(app, target):
    if app.suffix != '.app' or not app.is_dir() or app.is_symlink():
        raise ValueError('expected .app')
    paths = [app, *sorted(app.rglob('*'))]
    if any(p.is_symlink() or not (p.is_file() or p.is_dir()) for p in paths):
        raise ValueError('unexpected file type')
    with target.open('wb') as output, gzip.GzipFile(
        filename='', fileobj=output, mode='wb', mtime=0, compresslevel=6
    ) as stream, tarfile.open(fileobj=stream, mode='w', format=tarfile.USTAR_FORMAT) as tar:
        for path in paths:
            item = tarfile.TarInfo(str(path.relative_to(app.parent)))
            if path.is_dir():
                item.type = tarfile.DIRTYPE
                item.mode = 0o755
                tar.addfile(item)
            else:
                item.mode = 0o755 if path.stat().st_mode & 0o111 else 0o644
                item.size = path.stat().st_size
                with path.open('rb') as body:
                    tar.addfile(item, body)


if __name__ == '__main__':
    archive(Path(sys.argv[1]), Path(sys.argv[2]))
