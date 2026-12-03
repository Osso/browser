#!/usr/bin/env python3
"""Extract a conservative, native CSS subset from a local EasyList snapshot."""

import argparse
import hashlib
import json
import re
import tempfile
from collections import defaultdict
from pathlib import Path

ASSETS = Path(__file__).resolve().parents[1] / "assets" / "easylist"
MAX_SELECTOR_LENGTH = 1024
MAX_FUNCTION_DEPTH = 2
LABEL = r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?"
HOST = rf"(?:{LABEL}\.)+{LABEL}"
HOSTNAME = re.compile(HOST, re.ASCII | re.IGNORECASE)
EXCEPTION_HOST = re.compile(
    rf"^(?:\|\||\|https?://)({HOST})(?=[\^/?|]|:[0-9]+(?:[\^/?|]|$))",
    re.ASCII | re.IGNORECASE,
)
HIDE_OPTION = re.compile(
    r"[$,][ \t]*(?:elemhide|specifichide|ehide|shide|document)[ \t]*(?=,|$)",
    re.ASCII | re.IGNORECASE,
)

# Recognize deliberately limited CSS syntax, rather than trying to blacklist
# every extension to EasyList's cosmetic syntax. Escaped identifiers, CSS
# comments, namespaces and pseudo-elements are outside this subset.
IDENT = r"-?[a-zA-Z_][a-zA-Z0-9_-]*"
SPACE = r"[ \t]*"
STRING = (
    r"""(?:"(?:[^"\\\x00-\x1f\x7f]|\\["\\])*"|'(?:[^'\\\x00-\x1f\x7f]|\\['\\])*')"""
)
ATTRIBUTE = rf"\[{SPACE}{IDENT}(?:{SPACE}[~|^$*]?={SPACE}(?:{STRING}|{IDENT})(?:[ \t]+[iIsS])?)?{SPACE}\]"
PSEUDO = r":(?:empty|first-child|last-child|only-child|first-of-type|last-of-type|only-of-type)"
NTH = r":nth-(?:last-)?(?:child|of-type)\([ \t]*(?:odd|even|[+-]?\d+|[+-]?\d*n(?:[ \t]*[+-][ \t]*\d+)?)[ \t]*\)"


def selector_list(depth, relative=False, inside_has=False):
    qualifier = rf"(?:[.#]{IDENT}|{ATTRIBUTE}|{PSEUDO}|{NTH})"
    if depth:
        nested = selector_list(depth - 1, inside_has=inside_has)
        qualifier = rf"(?:{qualifier}|:(?:not|is|where)\({nested}\))"
        if not inside_has:
            relatives = selector_list(depth - 1, relative=True, inside_has=True)
            qualifier = rf"(?:{qualifier}|:has\({relatives}\))"
    # A bare type, or one or more qualifiers with an optional type prefix.
    # Include the recursive qualifier only once at each nesting level.
    type_selector = rf"(?:{IDENT}|\*)"
    compound = rf"(?:{type_selector}?{qualifier}+|{type_selector})"
    chain = rf"{compound}(?:(?:{SPACE}[>+~]{SPACE}|[ \t]+){compound})*"
    if relative:
        chain = rf"(?:[>+~]{SPACE})?{chain}"
    return rf"{SPACE}{chain}(?:{SPACE},{SPACE}{chain})*{SPACE}"


NATIVE_SELECTOR = re.compile(selector_list(MAX_FUNCTION_DEPTH), re.ASCII)


def literal_hostname(value):
    return bool(
        len(value) <= 253
        and HOSTNAME.fullmatch(value)
        and not value.rsplit(".", 1)[-1].isdigit()
    )


def native_selector(value):
    return (
        0 < len(value) <= MAX_SELECTOR_LENGTH
        and not any(marker in value for marker in ("{", "}", "<", ";", "/*", "*/"))
        and NATIVE_SELECTOR.fullmatch(value) is not None
    )


def exception_hostname(line):
    pattern, separator, options = line[2:].partition("$")
    if not separator or not HIDE_OPTION.search(separator + options):
        return None
    # Ignoring paths and other restrictions can only disable more cosmetics.
    # Unanchored/wildcard patterns cannot safely be reduced to literal hosts.
    match = EXCEPTION_HOST.match(pattern)
    if not match or not literal_hostname(match[1]):
        raise ValueError(f"cannot scope cosmetic disabling exception: {line}")
    return match[1].lower()


def nonempty_lines(text):
    # Only CR and LF separate records; Unicode separators can occur in selectors.
    return (match[0] for match in re.finditer(r"[^\r\n]+", text))


def domain_disabled(host, disabled_domains):
    while host:
        if host in disabled_domains:
            return True
        host = host.partition(".")[2]
    return False


def extract_rules(text):
    candidates = defaultdict(set)
    excepted_selectors = set()
    disabled_domains = set()
    for raw_line in nonempty_lines(text):
        line = raw_line.lstrip()
        if line.startswith("!#"):
            raise ValueError(f"unsupported EasyList directive: {line}")
        if not line or line.startswith(("!", "[Adblock")):
            continue
        if line.startswith("@@"):
            host = exception_hostname(line.rstrip())
            if host:
                disabled_domains.add(host)
            continue
        marker = re.search(r"#@?#", line)
        if not marker:
            continue
        selector = line[marker.end() :].strip(" \t")
        if marker[0] == "#@#":
            excepted_selectors.add(selector)
            continue
        hosts = line[: marker.start()].split(",")
        if not all(literal_hostname(host) for host in hosts):
            continue
        if native_selector(selector):
            for host in hosts:
                candidates[host.lower()].add(selector)

    rules = {}
    for host, selectors in sorted(candidates.items()):
        if domain_disabled(host, disabled_domains):
            continue
        remaining = sorted(selectors - excepted_selectors)
        if remaining:
            rules[host] = remaining
    # A disabled child of an allowed parent is not representable in the map
    # alone. The consumer must always consult this list before using the map.
    return rules, sorted(disabled_domains)


def provenance(data, text):
    metadata = {"input_sha256": hashlib.sha256(data).hexdigest()}
    for line in nonempty_lines(text):
        if not line.startswith("! "):
            continue
        if match := re.fullmatch(r"! (Version|Last modified|Commit): (.+)", line):
            metadata.setdefault(match[1].lower().replace(" ", "_"), match[2])
            if {"version", "last_modified", "commit"} <= metadata.keys():
                break
    return metadata


def write_json(path, value):
    with path.open("w", encoding="utf-8") as output:
        json.dump(value, output, ensure_ascii=True, indent=2, sort_keys=True)
        output.write("\n")


def build(input_file, output_dir):
    data = input_file.read_bytes()
    text = data.decode("utf-8-sig")
    rules, disabled_domains = extract_rules(text)
    if not rules:
        raise ValueError("snapshot contains no supported site-specific cosmetic rules")
    outputs = {
        output_dir / "cosmetic-rules.json": rules,
        output_dir / "disabled-domains.json": disabled_domains,
        output_dir / "provenance.json": provenance(data, text),
    }
    for path in outputs:
        if path.is_dir():
            raise ValueError(f"expected an output file, found a directory: {path}")
        if path.exists() and path.samefile(input_file):
            raise ValueError(f"output would overwrite the input snapshot: {path}")
    output_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output_dir) as staging:
        for path, value in outputs.items():
            write_json(Path(staging) / path.name, value)
        for path in outputs:
            (Path(staging) / path.name).replace(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="local EasyList text file")
    parser.add_argument("--output-dir", type=Path, default=ASSETS)
    args = parser.parse_args()
    try:
        build(args.input, args.output_dir)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{parser.prog}: {error}\n")


if __name__ == "__main__":
    main()
