import csv
import hashlib
import json
import re
from collections import defaultdict
from functools import lru_cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
ORIGINAL_COLUMNS = ("ID", "Kind", "Source", "Item", "Reference")
ORIGINAL_SHA256 = "8478a98f77760045ac07cfd04f5167aa7bea294e58e512584cae1fc42c61f8ee"
FEATURE_IDS_SHA256 = "65360fff4b4eb2f19486ee7dfe6b6bb44f1de2e2094f7642d152de77296953f3"
GROUPS = dict(N=5, V=2, Q=8, L=6, R=6, D=8, A=5, I=9, H=26, B=4)
CASES = {f"{group}{n:02}" for group, size in GROUPS.items() for n in range(1, size + 1)}
MODES = ("E-Hentai", "ExHentai authenticated", "nhentai", "Mixed", "Offline")
LABELS = {"Native", "Local", "EH lead", "API lead", "Review", "Unknown", "Separate", "Restricted",
          "Replace", "External", "Folder", "Combine", "Isolate", "Offline error", "Candidate", "Not requested"}
NONE = "None identified"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def table(name, key):
    rows = {}
    with (DOCS / "coverage" / name).open(encoding="utf-8-sig", newline="") as handle:
        reader = csv.DictReader(handle, strict=True)
        fields = reader.fieldnames or []
        require(key in fields and len(set(fields)) == len(fields), f"{name}: bad header")
        for row in reader:
            where = f"{name}:{reader.line_num}"
            require(None not in row and None not in row.values(), f"{where}: wrong field count")
            ident = row[key]
            require(ident.strip() and ident not in rows, f"{where}: missing or duplicate {key}")
            rows[ident] = row
    return rows


@lru_cache(None)
def file(name):
    require(not Path(name).anchor and ".." not in Path(name).parts, f"invalid repository path: {name}")
    path = (ROOT / name).resolve()
    require(ROOT in path.parents and path.is_file()
            and path.stat().st_size, f"missing or invalid repository file: {name}")
    return path


@lru_cache(None)
def check_source(ref):
    name, _, symbol = ref.partition("::")
    source = file(name).read_text(encoding="utf-8-sig")
    if "::" in ref:
        require(symbol.isidentifier(), f"invalid check: {ref}")
        if name.endswith(".rs"):
            pattern = rf"^\s*#\[test\]\s*fn\s+{symbol}\s*\("
        else:
            require(name == "scripts/desktop_test.cs", f"unknown named check: {ref}")
            pattern = rf"^\s*(?:static\s+)?(?:int|void)\s+{symbol}\s*\("
    else:
        patterns = {"apps/desktop/tests/design.rs": r"^#\[test\]",
                    "scripts/brand_test.py": r"^\s*def test_",
                    "scripts/package_test.ps1": r"^function Assert-Executable\b"}
        require(name in patterns, f"expected a named check: {ref}")
        pattern = patterns[name]
    require(re.search(pattern, source, re.M), f"check not found: {ref}")


def result(ident, value, proof, eligible=True):
    status = value.strip().lower()
    require(status in {"not run", "blocked", "fail", "failed", "pass", "passed"},
            f"{ident}: invalid result {value!r}")
    if status not in {"pass", "passed"}:
        return False
    require(eligible and proof.strip(), f"{ident}: unsupported pass or missing proof")
    name, _, anchor = proof.strip().strip("`").partition("#")
    evidence = file(name)
    require(evidence != DOCS / "FEATURE-MATRIX.md" and DOCS / "coverage" not in evidence.parents
            and evidence.suffix.lower() not in {".rs", ".cs", ".py", ".ps1", ".iss", ".yml"},
            f"{ident}: source and checklists are not execution evidence")
    if anchor:
        text = evidence.read_text(encoding="utf-8-sig")
        headings = re.findall(r"^#+\s+(.+)$", text, re.M)
        require(any(re.sub(r"[^\w -]", "", h.lower()).replace(" ", "-") == anchor for h in headings),
                f"{ident}: missing evidence heading {anchor}")
    return True


def matrix():
    cases = {}
    passed = set()
    records = set()
    results = False
    for line in (DOCS / "FEATURE-MATRIX.md").read_text(encoding="utf-8-sig").splitlines():
        if not line.startswith("|"):
            continue
        cells = [c.strip() for c in line.strip("|").split("|")]
        if cells[0] == "Case ID":
            results = True
        elif results and not cells[0].startswith("---"):
            require(len(cells) == 5 and all(cells), "incomplete matrix evidence row")
            key, _, _, status, proof = cells
            require(key in CASES and key not in records, f"invalid evidence case: {key}")
            records.add(key)
            if result(key, status, proof):
                passed.add(key)
        elif cells[0].startswith("["):
            require(len(cells) == 6 and all(cells), f"incomplete matrix row: {cells[0]}")
            mark, key = cells[0].rsplit(maxsplit=1)
            require(mark in {"[ ]", "[x]", "[X]"} and key not in cases, f"bad case: {cells[0]}")
            cases[key] = (mark != "[ ]", cells[-1])
    require(cases.keys() == CASES, f"matrix ID mismatch: {CASES ^ cases.keys()}")
    require(results and passed == {k for k, (checked, _) in cases.items() if checked},
            "matrix checkboxes must match documented passes")
    return cases


def main():
    leads = table("Folio-Coverage.csv", "ID")
    features = table("Behaviors.csv", "Feature ID")
    providers = table("Providers.csv", "Feature ID")
    cases = matrix()
    original = [[leads[key][col] for col in ORIGINAL_COLUMNS] for key in sorted(leads)]
    require(hashlib.sha256(json.dumps(original).encode()).hexdigest() == ORIGINAL_SHA256,
            "original F0001-F2745 inventory changed")
    require(hashlib.sha256("\n".join(sorted(features)).encode()).hexdigest() == FEATURE_IDS_SHA256,
            "expected the 564 original feature IDs")
    require(providers.keys() == features.keys(), f"provider index mismatch: {providers.keys() ^ features.keys()}")
    reverse = defaultdict(set)
    for key, lead in leads.items():
        kind = lead["Disposition"]
        targets = lead["Feature IDs"].split()
        canonical = lead["Canonical ID"]
        require(lead["Windows behavior or rationale"].strip(), f"{key}: missing rationale")
        if kind in {"Internal", "Platform only"}:
            require(not any((targets, canonical, lead["Implementation"], lead["Test IDs"]))
                    and lead["Result"] == "Not applicable", f"{key}: inconsistent exclusion")
            continue
        require(kind in {"Mapped", "Replacement", "Windows equivalent", "Duplicate", "Candidate only"}
                and targets and set(targets) <= features.keys(), f"{key}: unresolved feature or disposition")
        if kind == "Duplicate":
            require(canonical in leads and leads[canonical]["Disposition"] in {"Mapped", "Replacement", "Windows equivalent"}
                    and leads[canonical]["Feature IDs"] == lead["Feature IDs"]
                    and canonical in lead["Windows behavior or rationale"], f"{key}: invalid canonical ID")
        else:
            require(not canonical, f"{key}: unexpected canonical ID")
        expected = set()
        for target in targets:
            reverse[target].add(key)
            expected.update(features[target]["Matrix cases"].split())
        require(lead["Implementation"] == "Behaviors.csv: " + lead["Feature IDs"]
                and set(lead["Test IDs"].split()) == expected and bool(expected) == (kind != "Candidate only"),
                f"{key}: broken implementation or test link")
        result(key, lead["Result"], lead["Proof"], all(features[t]["Implementation"] == "Mapped" for t in targets))

    checks = {}
    for key, feature in features.items():
        provider = providers[key]
        state = feature["Implementation"]
        scope = feature["Scope"]
        links = feature["Matrix cases"].split()
        candidate = scope == "Candidate only"
        states = {"Candidate only": {"Candidate"}, "Historical only": {"Historical"}}
        require(scope in {*states, "Review target", "Windows equivalent", "Restricted"}
                and state in states.get(scope, {"Mapped", "Partial"})
                and feature["Windows behavior or review boundary"].strip()
                and (state == "Mapped" or feature["Limit or review boundary"].strip()), f"{key}: unresolved scope")
        require(set(links) <= CASES and len(links) == len(set(links)) and bool(links) != candidate, f"{key}: missing or invalid matrix link")
        require(set(feature["Source IDs"].split()) == reverse[key], f"{key}: lead index mismatch")
        require(all(re.fullmatch(r"[MK][1-9]\d*", link) or link in cases for link in feature["Brief lines"].split()),
                f"{key}: invalid brief reference")
        evidence = (feature["Brief lines"] + " " + feature["Source IDs"]).split()
        require(evidence and provider["Evidence"].split() == evidence and all(provider[m] in LABELS for m in MODES),
                f"{key}: incomplete provider row")
        native = feature["Native source"]
        if not candidate or native != NONE:
            for path in native.split("; "):
                require(file(path).suffix in {".rs", ".cs", ".rc", ".ps1", ".yml", ".iss", ".md"},
                        f"{key}: invalid source {path}")
        tests = feature["Related test source"]
        coverage = "Scope review" if candidate else "Scenario only" if tests == NONE else "Related checks only"
        require(coverage == feature["Verification coverage"] == provider["Verification coverage"]
                and state == provider["Implementation"] and feature["Windows result"] == provider["Windows result"],
                f"{key}: inconsistent provider status or test coverage")
        kinds = set()
        if tests != NONE:
            for ref in tests.split("; "):
                check_source(ref)
                kinds.add("desktop" if ref.startswith("scripts/desktop_test.cs::") else "related")
        for case in links:
            checks.setdefault(case, set()).update(kinds)
        for row, fields in ((feature, ["Windows result"]), (provider, ["Windows result", "Live result", "Simulated result"])):
            for field in fields:
                result(key, row[field], row["Proof"], state == "Mapped")
    for case, (_, label) in cases.items():
        if case.startswith("B"):
            expected = "Design review"
        else:
            require(case in checks, f"{case}: no feature link")
            kinds = checks[case]
            if "desktop" in kinds:
                expected = "Desktop script + related checks" if "related" in kinds else "Desktop script"
            else:
                expected = "Related checks" if kinds else "Scenario only"
        require(label == expected, f"{case}: expected {expected}")
    print(f"Coverage links: {len(leads)} leads, {len(features)} targets, {len(cases)} scenarios")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, csv.Error) as error:
        raise SystemExit(f"Coverage: {error}") from None
