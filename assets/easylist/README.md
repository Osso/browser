# EasyList cosmetic rules

Source: **The EasyList authors (https://easylist.to/)**. This directory contains a modified subset of the [official EasyList snapshot](https://easylist.to/easylist/easylist.txt). `provenance.json` records the source version, last modified date, upstream commit, and SHA-256 of the original downloaded bytes. This subset is distributed under [Creative Commons Attribution-ShareAlike 3.0 Unported](LICENSE-CC-BY-SA-3.0.txt), one of the [licenses EasyList offers](https://easylist.to/pages/licence.html).

## Refresh

From the repository root, run:

```sh
curl --fail --location --output easylist.txt https://easylist.to/easylist/easylist.txt &&
  python3 scripts/update_cosmetic_rules.py easylist.txt
python3 -m unittest discover -s scripts -p test_update_cosmetic_rules.py
```

The generator only reads a local UTF-8 file. Review the three generated JSON files before committing them. Remove `easylist.txt`; do not commit the full download.

## Output contract

- `cosmetic-rules.json` is an object of lowercase literal hostnames to sorted, unique native CSS selectors. A hostname matches itself and its subdomains on a dot boundary.
- `disabled-domains.json` is a sorted array of lowercase literal hostnames. A consumer must check it **before** using any cosmetic rules. A disabled hostname also disables all its subdomains, including rules inherited from a non-disabled parent.
- `provenance.json` identifies the input. The generator does not add a local timestamp, so the same input bytes produce the same output bytes.

The generator drops generic rules, rules with excluded or unsupported domains, and anything outside a conservative CSS subset. This includes procedural and scriptlet syntax, styles, pseudo-elements, and CSS escapes outside supported quoted attribute values. It removes any exact selector named by a `#@#` exception on a non-comment line, regardless of the exception's domain or line order. It widens positive `elemhide`, `specifichide`, and `document` exceptions to the whole literal hostname and its subdomains. An exception without a safe literal hostname or an unsupported list directive stops the build.
