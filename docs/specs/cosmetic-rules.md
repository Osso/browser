# Offline cosmetic rules

The offline EasyList generator prepares browser assets from a local text snapshot. It does not download the snapshot or apply its rules. See the [asset README](../../assets/easylist/README.md) for refresh instructions and the output schema.

## What it must do

- [x] Emit deterministic hostname-to-selector JSON. Use only positive literal hostnames, and omit an entire rule if any domain it names is excluded or unsupported.
- [x] Read LF, CRLF, and CR as line endings for both rules and source metadata. A Unicode separator inside a quoted selector or comment does not start another rule. Trim only spaces and tabs around selectors; a nonbreaking space must not turn an unsupported selector into a different rule or exception.
- [x] Omit generic rules, network rules, and selectors outside the supported native CSS subset. Do not emit procedural selectors, scriptlets, styles, or selectors that can inject CSS syntax.
- [x] Suppress exact `#@#` selectors across all hostnames. Widen supported site-level hiding exceptions to whole hostnames and subdomains, and stop the build when an exception cannot be scoped safely.
- [x] Before writing any generated assets, reject an output path that is a directory or refers to the input snapshot.
- [x] If the input yields no supported rules or writing a staged JSON file fails, leave all three previous assets unchanged.
- [x] Record the exact source digest and available list metadata. Include `shreddit-ad-post` under `reddit.com` in the bundled snapshot.

## How it works

- [Refresh and output contract](../../assets/easylist/README.md)

## Implementation inventory

- `scripts/update_cosmetic_rules.py`: Local snapshot to JSON generator.
- `assets/easylist/`: Generated rules, disable list, provenance, and source license.

## Tests asserting this spec

- `scripts/test_update_cosmetic_rules.py`: Import limits, exceptions, deterministic CLI output, provenance, and the bundled Reddit selector.

## Known gaps (current cycle)

None for the offline generator.

## Out of scope

Runtime filtering, deployment, and downloading lists from the generator.
