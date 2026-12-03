#!/usr/bin/env python3
"""Import Firefox Multi-Account Containers and site assignments, not session data."""

import argparse
import io
import json
import os
import re
import shutil
import sqlite3
import stat
import struct
import sys
import tempfile
import unicodedata
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path
from uuid import UUID

PROFILE = Path.home() / ".mozilla/firefox/mki81f0c.default"
DATABASE = "3647222921wleabcEoxlt-eengsairo.sqlite"
SITE_PREFIX = "siteContainerMap@@_"
WILDCARD_PREFIX = "wildcardMap@@_"
BROWSER_COLORS = (
    "blue",
    "turquoise",
    "green",
    "yellow",
    "orange",
    "red",
    "pink",
    "purple",
    "toolbar",
)


def find_database(profile, prefs):
    uuid_pref = re.compile(r'^user_pref\("extensions\.webextensions\.uuids", (.+)\);$')
    match = None
    with prefs.open(encoding="utf-8") as source:
        for line in source:
            # Keep the first match, but validate UTF-8 through the end of the file.
            if match is None:
                match = uuid_pref.match(line)
    if not match:
        raise ValueError("Firefox extension UUID preference not found")
    encoded = json.loads(match[1])
    if not isinstance(encoded, str):
        raise ValueError("prefs.js: extensions.webextensions.uuids must be a string")
    uuids = json.loads(encoded)
    if not isinstance(uuids, dict):
        raise ValueError(
            "prefs.js: extensions.webextensions.uuids must contain a JSON object"
        )
    if "@testpilot-containers" not in uuids:
        raise ValueError("Multi-Account Containers extension UUID not found")
    value = uuids["@testpilot-containers"]
    if not isinstance(value, str):
        raise ValueError("prefs.js: Multi-Account Containers UUID must be a string")
    uuid = UUID(value)
    origin = f"moz-extension+++{uuid}^userContextId=4294967295"
    return profile / "storage/default" / origin / "idb" / DATABASE


def copy_database(source, destination):
    wal = source.with_name(source.name + "-wal")

    def signature(path):
        try:
            info = path.stat()
        except FileNotFoundError:
            return None
        return info.st_ino, info.st_size, info.st_mtime_ns

    paths = (source, wal)
    before = [signature(path) for path in paths]
    shutil.copyfile(source, destination / source.name)
    if before[1] is not None:
        shutil.copyfile(wal, destination / wal.name)
    if [signature(path) for path in paths] != before:
        raise ValueError("Firefox changed the assignment database during copy; retry")
    return destination / source.name


def idb_prefix(text):
    return b"\x30" + bytes(ord(char) + 1 for char in text)


def prefix_end(prefix):
    # Our ASCII assignment prefixes end in an encoded underscore, never 0xff.
    return prefix[:-1] + bytes([prefix[-1] + 1])


def decode_idb_hostname(encoded):
    # Gecko's ordered UTF-16 key encoding (dom/indexedDB/Key.cpp).
    # Firefox can omit trailing zero bytes, including the string terminator.
    stream = io.BytesIO(encoded)
    utf16 = bytearray()
    while byte := stream.read(1):
        first = byte[0]
        if first == 0:
            if stream.read():
                raise ValueError("unexpected bytes after the IndexedDB string")
            break
        if first < 0x80:
            unit = first - 1
        elif first < 0xC0:
            pair = byte + stream.read(1).ljust(1, b"\0")
            unit = int.from_bytes(pair, "big") - 0x8000 + 0x7F
        else:
            triple = byte + stream.read(2).ljust(2, b"\0")
            unit = (int.from_bytes(triple, "big") >> 6) & 0xFFFF
        utf16.extend(unit.to_bytes(2, "little"))
    host = utf16.decode("utf-16-le")
    if not host:
        raise ValueError("site record has no hostname in its key")
    return host


def read_exact(stream, size):
    result = stream.read(size)
    if len(result) != size:
        raise ValueError("truncated binary data")
    return result


def snappy_size(stream):
    size = 0
    for shift in range(0, 32, 7):
        byte = read_exact(stream, 1)[0]
        size |= (byte & 0x7F) << shift
        if byte < 0x80 and size <= 0xFFFFFFFF:
            return size
    raise ValueError("invalid Snappy size")


def read_copy_tag(stream, kind, parameter):
    if kind == 1:
        length = 4 + (parameter & 7)
        offset = ((parameter >> 3) << 8) | read_exact(stream, 1)[0]
    else:
        length = parameter + 1
        offset = int.from_bytes(read_exact(stream, 2 if kind == 2 else 4), "little")
    return length, offset


def decompress_snappy(data):
    # Raw Snappy block, not the framed stream format.
    stream = io.BytesIO(data)
    size = snappy_size(stream)
    out = bytearray()
    while tag := stream.read(1):
        kind, parameter = tag[0] & 3, tag[0] >> 2
        if kind == 0:
            if parameter >= 60:
                parameter = int.from_bytes(read_exact(stream, parameter - 59), "little")
            out.extend(read_exact(stream, parameter + 1))
        else:
            length, offset = read_copy_tag(stream, kind, parameter)
            if not 0 < offset <= len(out):
                raise ValueError("invalid Snappy copy offset")
            start = len(out) - offset
            if length <= offset:
                out.extend(out[start : start + length])
            else:
                # An overlapping copy repeats the bytes between start and the write position.
                pattern = out[start:]
                repeats = (length + offset - 1) // offset
                out.extend((pattern * repeats)[:length])
        if len(out) > size:
            raise ValueError("invalid Snappy output length")
    if len(out) != size:
        raise ValueError("invalid Snappy output length")
    return out


def clone_pair(stream):
    value, tag = struct.unpack("<II", read_exact(stream, 8))
    return tag, value


def clone_scalar(stream, tag, value):
    # SpiderMonkey StructuredClone.cpp: primitives in a plain assignment object.
    if tag == 0xFFFF0004:
        if value & 0x40000000:
            raise ValueError("unsupported shared structured-clone string")
        latin1 = bool(value & 0x80000000)
        size = (value & 0x3FFFFFFF) * (1 if latin1 else 2)
        padded = read_exact(stream, (size + 7) & ~7)
        return padded[:size].decode("latin-1" if latin1 else "utf-16-le")
    if tag == 0xFFFF0003:
        return struct.unpack("<i", struct.pack("<I", value))[0]
    if tag == 0xFFFF0002:
        return bool(value)
    if tag in (0xFFFF0000, 0xFFFF0001):
        return None
    raise ValueError("unsupported structured-clone property type")


def decode_context_id(data):
    stream = io.BytesIO(decompress_snappy(data))
    if clone_pair(stream)[0] != 0xFFF10000 or clone_pair(stream) != (0xFFFF0008, 0):
        raise ValueError("expected a structured-clone object")
    context_id = None
    while (pair := clone_pair(stream)) != (0xFFFF0013, 0):
        if pair[0] != 0xFFFF0004:
            raise ValueError("expected a structured-clone property name")
        key = clone_scalar(stream, *pair)
        value = clone_scalar(stream, *clone_pair(stream))
        if key == "userContextId":
            context_id = value
    if stream.read(1):
        raise ValueError("unexpected bytes after the structured-clone object")
    if type(context_id) is int:
        return context_id
    if isinstance(context_id, str) and re.fullmatch(r"[0-9]{1,10}", context_id):
        return int(context_id)
    raise ValueError("missing or invalid userContextId")


def read_assignments(database):
    assignments = {}
    unreadable = Counter()
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        store = db.execute(
            "SELECT id FROM object_store WHERE name = 'storage-local-data'"
        ).fetchone()
        if store is None:
            raise ValueError(
                "Firefox assignment database has no storage-local-data store"
            )
        query = "FROM object_data WHERE object_store_id = ? AND key >= ? AND key < ?"
        prefix = idb_prefix(SITE_PREFIX)
        for key, data, file_ids in db.execute(
            "SELECT key, data, file_ids " + query,
            (store[0], prefix, prefix_end(prefix)),
        ):
            try:
                if file_ids or not isinstance(data, bytes):
                    raise ValueError("site record has external structured-clone data")
                assignments[decode_idb_hostname(key[len(prefix) :])] = (
                    decode_context_id(data)
                )
            except UnicodeError:
                unreadable["invalid IndexedDB or structured-clone text"] += 1
            except ValueError as error:
                unreadable[str(error)] += 1
        prefix = idb_prefix(WILDCARD_PREFIX)
        (wildcards,) = db.execute(
            "SELECT count(*) " + query, (store[0], prefix, prefix_end(prefix))
        ).fetchone()
        if wildcards:
            unreadable["unsupported wildcard assignment record"] = wildcards
    return assignments, unreadable


def read_public_identities(path):
    document = json.loads(path.read_text(encoding="utf-8"))
    identities = document.get("identities") if isinstance(document, dict) else None
    if not isinstance(identities, list):
        raise ValueError("containers.json: identities must be an array")
    public = {}
    for index, item in enumerate(identities):
        if not isinstance(item, dict):
            raise ValueError(f"containers.json: identities[{index}] must be an object")
        visible = item.get("public", False)
        if not isinstance(visible, bool):
            raise ValueError(
                f"containers.json: identities[{index}].public must be a boolean"
            )
        if not visible:
            continue
        context_id = item.get("userContextId")
        if type(context_id) is not int:
            raise ValueError(
                f"containers.json: identities[{index}].userContextId must be an integer"
            )
        if context_id in public:
            raise ValueError(
                f"containers.json: duplicate public userContextId {context_id}"
            )
        public[context_id] = item
    return public


def import_containers(profile):
    with tempfile.TemporaryDirectory(prefix="ff-containers-") as directory:
        temp = Path(directory)
        prefs = temp / "prefs.js"
        containers = temp / "containers.json"
        shutil.copyfile(profile / prefs.name, prefs)
        shutil.copyfile(profile / containers.name, containers)
        public = read_public_identities(containers)
        db = copy_database(find_database(profile, prefs), temp)
        assignments, unreadable = read_assignments(db)

    sites = defaultdict(list)
    nonpublic = 0
    for host, context_id in assignments.items():
        if context_id not in public:
            nonpublic += 1
            continue
        plain = host.removeprefix("www.")
        sites[context_id].append(host if plain in assignments else plain)
    entries = make_entries(public, sites)
    return entries, nonpublic, unreadable


def allocate_identifier(name, next_suffix):
    ascii_name = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode()
    base = re.sub(r"[^a-z0-9]+", "-", ascii_name.lower()).strip("-") or "container"
    identifier = base
    if base in next_suffix:
        suffix = next_suffix[base]
        while (identifier := f"{base}-{suffix}") in next_suffix:
            suffix += 1
        next_suffix[base] = suffix + 1
    next_suffix[identifier] = 2
    return identifier


def make_entries(public, sites):
    entries = []
    next_suffix = {}
    for context_id, item in sorted(public.items()):
        name = item.get("name") or item.get("l10nId")
        if not isinstance(name, str) or not name.strip():
            raise ValueError(
                f"containers.json: public container {context_id} needs a nonblank name"
            )
        color = item.get("color")
        if color == "gray":
            color = "toolbar"
        if color not in BROWSER_COLORS:
            raise ValueError(
                f"containers.json: public container {context_id} has unsupported color {color!r}"
            )
        icon = item.get("icon")
        if not isinstance(icon, str):
            raise ValueError(
                f"containers.json: public container {context_id} needs a string icon"
            )
        entries.append(
            {
                "id": allocate_identifier(name, next_suffix),
                "name": name,
                "color": color,
                "icon": icon,
                "sites": sorted(sites[context_id]),
            }
        )
    return entries


def render_toml(entries):
    # JSON strings and string arrays use TOML-compatible escapes except raw DEL.
    result = []
    for entry in entries:
        result.append("[[container]]\n")
        for key, value in entry.items():
            encoded = json.dumps(value, ensure_ascii=False).replace("\x7f", "\\u007f")
            result.append(f"{key} = {encoded}\n")
        result.append("\n")
    return "".join(result).rstrip() + "\n" if result else ""


def write_config(path, contents):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    mode = 0o600
    try:
        existing = os.open(path, os.O_WRONLY)
    except FileNotFoundError:
        pass
    else:
        with os.fdopen(existing, "wb") as file:
            current = os.fstat(file.fileno()).st_mode
            if not stat.S_ISREG(current):
                file.write(contents)
                return
            mode = current & 0o777

    with tempfile.TemporaryDirectory(dir=path.parent) as directory:
        pending = Path(directory) / "containers.toml"
        with pending.open("xb") as file:
            file.write(contents)
            file.flush()
            os.fchmod(file.fileno(), mode)
            os.fsync(file.fileno())
        pending.replace(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    default_config = os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config"
    parser.add_argument("--profile", type=Path, default=PROFILE)
    parser.add_argument(
        "--out", type=Path, default=Path(default_config) / "browser/containers.toml"
    )
    args = parser.parse_args()
    profile, out = args.profile.expanduser().resolve(), args.out.expanduser().resolve()
    if out.is_relative_to(profile):
        parser.error("the output cannot be inside the read-only Firefox profile")
    try:
        entries, nonpublic, unreadable = import_containers(profile)
        contents = render_toml(entries).encode("utf-8")
        write_config(out, contents)
    except (KeyError, OSError, ValueError, sqlite3.Error) as error:
        parser.exit(1, f"Import failed: {error}\n")
    # The report uses the terminal encoding; the config above always uses UTF-8.
    sys.stdout.reconfigure(errors="backslashreplace")
    for entry in entries:
        print(f"{entry['name']}: {len(entry['sites'])}")
    print(
        f"Total: {len(entries)} containers, {sum(len(entry['sites']) for entry in entries)} sites"
    )
    print(f"Dropped assignments to non-public or missing containers: {nonpublic}")
    print(f"Undecodable assignment records: {sum(unreadable.values())}")
    for reason, count in sorted(unreadable.items()):
        print(f"  {count}: {reason}", file=sys.stderr)


if __name__ == "__main__":
    main()
