"""Checks the text catalogs of the phone apps: `python -X utf8 mobile/tools/i18n.py [language ...]`.

Czech is the measure: every other language has the same files with the same keys, the same
{placeholders}, and for each text with a number the forms its own language needs. English is the
key itself, so its files only hold what differs from it. <language>.json may also hold a text of the
desktop app that needs another word on a phone; the phone's word wins.
"""

import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1] / "i18n"
# Czech also has "many", for numbers that aren't whole.
FORMS = {"cs": {"one", "few", "other"}, "es": {"one", "other"}, "id": {"other"}, "zh": {"other"}}
HOLE = re.compile(r"\{(\w+)\}")


def read(path):
    def pairs(found):
        keys = [k for k, _ in found]
        for k in {k for k in keys if keys.count(k) > 1}:
            print(f"{path.name}: twice: {k}")
        return dict(found)

    return json.loads(path.read_text(encoding="utf8"), object_pairs_hook=pairs)


def check(lang):
    wrong = []
    desktop = read(ROOT.parents[1] / "app/src/locales/cs.json")
    for cs_file in sorted(ROOT.rglob("*cs.json")):
        path = cs_file.with_name(cs_file.name.replace("cs.json", f"{lang}.json"))
        name = path.relative_to(ROOT).as_posix()
        if not path.exists():
            wrong.append(f"{name}: missing")
            continue
        cs, own = read(cs_file), read(path)
        wrong += [f"{name}: no text for: {k}" for k in cs if k not in own]
        wrong += [f"{name}: not in Czech: {k}" for k in own if k not in cs and not (path.parent == ROOT and k in desktop)]
        for k in cs.keys() & own.keys():
            a, b = cs[k], own[k]
            if isinstance(a, dict) != isinstance(b, dict):
                wrong.append(f"{name}: with a number in only one of them: {k}")
                continue
            texts = b if isinstance(b, dict) else {"": b}
            if isinstance(b, dict) and set(b) - {"many" if lang == "cs" else ""} != FORMS[lang]:
                wrong.append(f"{name}: forms {sorted(b)}, wanted {sorted(FORMS[lang])}: {k}")
            holes = set(HOLE.findall(k))
            for form, text in texts.items():
                # An empty text takes a hint away on that system, and does so in every language.
                if a == "" or text == "":
                    if a != text:
                        wrong.append(f"{name}: empty in only one of them: {k}")
                elif not isinstance(text, str) or not text.strip():
                    wrong.append(f"{name}: empty: {k} {form}")
                elif set(HOLE.findall(text)) - holes or holes - set(HOLE.findall(text)) - ({"count"} if form == "one" else set()):
                    wrong.append(f"{name}: placeholders differ: {k} {form}")
                elif text != text.strip():
                    wrong.append(f"{name}: space at the edge: {k} {form}")
                elif "\n" in k and k.count("\n") != text.count("\n"):
                    wrong.append(f"{name}: lines differ: {k}")
    return wrong


if __name__ == "__main__":
    bad = 0
    for lang in sys.argv[1:] or FORMS:
        found = check(lang)
        bad += len(found)
        print(f"{lang}: {len(found)} problems")
        for line in found:
            print("  " + line)
    sys.exit(bad > 0)
