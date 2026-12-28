#!/usr/bin/env python3
"""Build the patched GIO TLS module without installing it system-wide."""

import argparse
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
import hashlib
from http.client import IncompleteRead
import io
import os
from pathlib import Path
import random
import socket
import stat
import subprocess
import tarfile
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import urlopen

VERSION = '2.90.1'
ARCHIVE = f'glib-networking-{VERSION}.tar.xz'
URL = f'https://download.gnome.org/sources/glib-networking/2.90/{ARCHIVE}'
SHA256 = 'ea95636590098355a05e3027579dba1a9a950b05e456b2488ea03d82e4b6c18a'
PATCH = Path(__file__).resolve().parent / 'patches' / f'glib-networking-{VERSION}.patch'
MODULE = Path('tls/gnutls/libgiognutls.so')


def transient(error):
    if isinstance(error, HTTPError):
        return error.code in (408, 429, 500, 502, 503, 504)
    if isinstance(error, URLError):
        error = error.reason
    if isinstance(error, socket.gaierror):
        return error.errno == socket.EAI_AGAIN
    return isinstance(error, (ConnectionError, TimeoutError, IncompleteRead))


def retry_delay(error, attempt):
    delay = 2 ** attempt + random.random()
    if isinstance(error, HTTPError) and error.headers.get('Retry-After'):
        value = error.headers['Retry-After'].strip(' \t')
        if value.isascii() and value.isdecimal():
            seconds = float(value)
        else:
            try:
                when = parsedate_to_datetime(value)
            except ValueError:
                print(f'Ignoring invalid Retry-After: {value!r}', flush=True)
                return delay
            if when.tzinfo is None:  # HTTP asctime dates are UTC (RFC 9110 §5.6.7).
                when = when.replace(tzinfo=timezone.utc)
            seconds = (when - datetime.now(timezone.utc)).total_seconds()
        delay = max(delay, seconds)
    return delay


def download():
    for attempt in range(3):
        try:
            with urlopen(URL, timeout=30) as response:
                return response.read()
        except (OSError, IncompleteRead) as error:
            if attempt == 2 or not transient(error):
                raise
            delay = retry_delay(error, attempt)
            if delay > 30:
                raise
            if isinstance(error, HTTPError):
                error.close()
            print(f'Download failed: {error}; retry in {delay:.1f}s', flush=True)
            time.sleep(delay)


def verify_archive(data):
    actual = hashlib.sha256(data).hexdigest()
    if actual != SHA256:
        raise ValueError(f'{ARCHIVE}: SHA256 mismatch (expected {SHA256}, got {actual})')


def cached_archive(cache):
    cache.mkdir(mode=0o700, exist_ok=True)
    info = cache.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError(f'Expected a private cache directory: {cache}')
    archive = cache / ARCHIVE
    if archive.exists():
        data = archive.read_bytes()
        verify_archive(data)
        return data

    data = download()
    verify_archive(data)
    with tempfile.TemporaryDirectory(dir=cache) as temp:
        candidate = Path(temp) / ARCHIVE
        candidate.write_bytes(data)
        candidate.chmod(0o600)
        os.replace(candidate, archive)
    return data


def build_inputs():
    """All that decides what the module contains: source, patch, options, libraries and compiler."""
    digest = hashlib.sha256()
    for path in (Path(__file__).resolve(), PATCH):
        digest.update(path.read_bytes())
    for command in (['pkg-config', '--modversion', 'gnutls', 'gio-2.0'], ['cc', '--version']):
        digest.update(subprocess.check_output(command))
    return digest.hexdigest()


def build(target):
    output = target.resolve() / 'browser-tls'
    output.mkdir(parents=True, exist_ok=True)
    module = output / MODULE.name
    record = output / 'inputs'
    inputs = build_inputs()
    if module.exists() and record.exists() and record.read_text() == inputs:
        print(f'Unchanged {module}')
        return
    record.unlink(missing_ok=True)
    data = cached_archive(output / 'cache')
    with tempfile.TemporaryDirectory(prefix='.build-', dir=output) as temp:
        work = Path(temp)
        with tarfile.open(fileobj=io.BytesIO(data), mode='r:xz') as archive:
            archive.extractall(work, filter='data')
        source = work / f'glib-networking-{VERSION}'
        subprocess.run(['patch', '--batch', '--forward', '--fuzz=0', '-p1', '-i', str(PATCH)],
                       cwd=source, check=True)
        build_dir = work / 'build'
        subprocess.run([
            'meson', 'setup', str(build_dir), str(source), '--prefix=/usr', '--buildtype=release',
            '--wrap-mode=nodownload', '-Dgnutls=enabled', '-Dopenssl=disabled',
            '-Dlibproxy=disabled', '-Dgnome_proxy=disabled', '-Denvironment_proxy=disabled',
            '-Dtests=false', '-Dinstalled_tests=false',
        ], check=True)
        subprocess.run(['ninja', '-C', str(build_dir), str(MODULE)], check=True)
        os.replace(build_dir / MODULE, module)
    record.write_text(inputs)
    print(f'Published {module}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target-dir', type=Path, default=Path('target'))
    args = parser.parse_args()
    try:
        build(args.target_dir)
    except (OSError, ValueError, IncompleteRead, tarfile.TarError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'Browser TLS build failed: {error}\n')


if __name__ == '__main__':
    main()
