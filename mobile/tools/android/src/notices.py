"""notices.py FFMPEG…: the licence notes of the files FFmpeg was really compiled from that aren't
plain LGPL, for licences/ffmpeg.txt. Fails when one of them is under the GPL: FFmpeg's own LGPL
configuration doesn't promise that there is none (see patches/ffmpeg-2-lgpl.patch).
"""
import os
import re
import sys

OTHER = ('Permission is hereby granted', 'Permission to use, copy', 'Redistribution and use')
COMMENT = {
    'c': re.compile(r'/\*.*?\*/|(?:^[ \t]*//.*\n)+', re.S | re.M),
    'asm': re.compile(r'(?:^[ \t]*;.*\n)+', re.M),
}


def read(file):
    with open(file, encoding='utf-8', errors='replace') as f:
        return f.read()


def compiled(root):
    """Every source of an object file, and what it includes."""
    found = set()

    def add(name, *folders):
        for folder in folders:
            file = os.path.realpath(os.path.join(folder, name))
            if file.startswith(root + os.sep) and os.path.isfile(file):
                if file not in found:
                    found.add(file)
                    if file.endswith('.asm'):  # nasm's includes are in no .d file
                        for inner in re.findall(r'^\s*%include\s+"(.*?)"', read(file), re.M):
                            add(inner, root, os.path.dirname(file))
                return

    for part in sorted(os.listdir(root)):
        if not part.startswith(('libav', 'libsw', 'fftools', 'compat')):
            continue
        for folder, _, names in os.walk(os.path.join(root, part)):
            for name in names:
                stem, end = os.path.splitext(os.path.join(folder, name))
                if end == '.o':
                    for source in ('.c', '.S', '.asm'):
                        add(stem + source, root)
                elif end == '.d':
                    for word in read(stem + end).replace('\\\n', ' ').split():
                        if not word.endswith(':'):
                            add(word, root)
    return sorted(found)


notes, gpl = {}, []
files = {}
for root in map(os.path.realpath, sys.argv[1:]):
    found = compiled(root)
    if len(found) < 500:
        sys.exit(f"{root}: only {len(found)} sources found, FFmpeg isn't built there")
    files.update((os.path.relpath(f, root).replace(os.sep, '/'), f) for f in found)
for name, file in sorted(files.items()):
    for note in COMMENT['asm' if file.endswith('.asm') else 'c'].findall(read(file)):
        lines = [re.sub(r'^[ \t]*(/\*+|\*+/|\*|//|;[*;]*)?[ \t]?|[ \t]*\**/?$', '', line)
                 for line in note.strip().split('\n')]
        plain = ' '.join(' '.join(lines).split())
        if re.search(r'GNU General Public License', plain):
            gpl.append(name)
        elif any(words in plain for words in OTHER):
            notes.setdefault(plain, ([], '\n'.join(lines).strip('\n')))[0].append(name)
if gpl:
    sys.exit('compiled into FFmpeg although under the GPL: ' + ' '.join(sorted(set(gpl))))

print("This software is based in part on the work of the Independent JPEG Group.\n")
print("Parts of FFmpeg come from elsewhere, with these notes. FFmpeg's changes to them are in its\n"
      "history at https://git.ffmpeg.org/ffmpeg.git.")
for names, text in notes.values():
    print(f'\n--- {", ".join(sorted(set(names)))}\n\n{text}')
