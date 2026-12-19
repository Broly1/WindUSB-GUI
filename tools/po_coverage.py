#!/usr/bin/env python3
"""Find user-facing strings that have no translation in po/.

Both apps read the same catalogs (po/*.po, template po/windusb.pot), so a
string added in any of these places needs an entry there:

  desktop GUI      src/*.rs                 tr("..."), trf("...", ..)
  desktop helper   src/main.rs              emit_progress("..."), "PULSE ...",
                                            Err("...") / Err(format!("...")) etc.
                                            (English on the wire, translated by
                                            the GUI with tr_msg)
  Android screens  android/app/src/main/java  t("..."), tf("...", ..)
  Android flasher  android/core/src/*.rs    rep.progress/pulse, Err(...), ok_or(...)
                                            (translated by jni_api.rs with tr_msg)

Values like {:.0} or {:?} count as {} (tr_msg matches any value there).
This is a heuristic scan: it can't see strings built at runtime. Run it from
the repository root:

    python3 tools/po_coverage.py          # exit 1 if anything is missing
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PO = ROOT / "po"

STR = r'"((?:[^"\\]|\\.)*)"'
DESKTOP_GUI = [r"\btr\(\s*&?" + STR, r"\btrf\(\s*" + STR]
DESKTOP_HELPER = [
    r"emit_progress\(\s*(?:&format!\()?" + STR,
    r'emit\(\s*"PULSE ((?:[^"\\]|\\.)*)"',
    r'emit\(&format!\("PULSE ((?:[^"\\]|\\.)*)"',
    r"Err\(\s*(?:format!\()?" + STR,
    r"return Err\(\s*(?:format!\()?" + STR,
    r"ProgressMsg::Error\(\s*(?:format!\()?" + STR,
    r"map_err\(\|[^|]*\|\s*format!\(" + STR,
]
KOTLIN = [r"\btf?\(\s*" + STR]
CORE = [
    r"(?:progress|pulse)\(\s*(?:&format!\()?" + STR,
    r"Err\(\s*(?:format!\()?" + STR,
    r"ok_or\(\s*" + STR,
    r"io_fail\([^,]*,[^,]*,\s*" + STR,
    r"const [A-Z_]+: &str = " + STR,
]


def norm(s):
    return re.sub(r"\{[^}]*\}", "{}", s.replace('\\"', '"'))


def user_facing(s):
    # Skip log lines, paths, protocol words and other non-sentences.
    return len(s) > 2 and s[:1].isupper() and not s.startswith(("RUN", "ERROR", "DONE"))


def scan(files, patterns):
    found = {}
    for f in files:
        text = f.read_text(errors="replace")
        for p in patterns:
            for m in re.finditer(p, text):
                s = norm(m.group(1))
                if user_facing(s):
                    found.setdefault(s, f"{f.relative_to(ROOT)}:{text[: m.start()].count(chr(10)) + 1}")
    return found


def catalog(path):
    text = path.read_text()
    pairs = re.findall(r'^msgid "((?:[^"\\]|\\.)*)"\nmsgstr "((?:[^"\\]|\\.)*)"', text, re.M)
    return {norm(a): b for a, b in pairs if a}


def main():
    sources = {}
    sources.update(scan(sorted((ROOT / "src").glob("*.rs")), DESKTOP_GUI))
    sources.update(scan([ROOT / "src" / "main.rs"], DESKTOP_HELPER))
    sources.update(scan(sorted((ROOT / "android/app/src/main/java").rglob("*.kt")), KOTLIN))
    core_files = [f for f in sorted((ROOT / "android/core/src").glob("*.rs")) if f.name != "i18n.rs"]
    sources.update(scan(core_files, CORE))

    template = catalog(PO / "windusb.pot")
    langs = {p.stem: catalog(p) for p in sorted(PO.glob("*.po"))}
    bad = False

    # Like the app's tr_msg: a msgid's {} matches any value, so a source
    # string such as "Writing image: 0 / {} MB" is covered by "... {} / {} MB".
    patterns = [re.compile("^" + ".+".join(map(re.escape, m.split("{}"))) + "$") for m in template]

    def covered(s):
        return s in template or any(p.match(s.replace("{}", "0")) for p in patterns)

    missing = {s: w for s, w in sources.items() if not covered(s)}
    if missing:
        bad = True
        print(f"Not in po/windusb.pot ({len(missing)}): add a msgid there and in every .po")
        for s, w in sorted(missing.items(), key=lambda x: x[1]):
            print(f"  {w}: {s}")
    for lang, cat in langs.items():
        untranslated = sorted(s for s in template if not cat.get(s))
        if untranslated:
            bad = True
            print(f"{lang}.po: {len(untranslated)} untranslated")
            for s in untranslated:
                print(f"  {s}")
    if not bad:
        print(f"OK: {len(sources)} strings found in the sources, all in the template; "
              f"{len(template)} entries translated in {', '.join(langs)}")
    return 1 if bad else 0


sys.exit(main())
