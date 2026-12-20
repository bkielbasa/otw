#!/usr/bin/env python3
"""The index of the Windows oracle's probes, from notes/*.md (#1137).

  index.py                 every notes file: name, program, issues, what it prints, kept as
  index.py WORD_OR_ISSUE   only those whose name, program or line has WORD,
                           or whose issues have the number (#1066 or 1066)
  index.py --check         exit 1 unless every probe source file here is named
                           by a notes file's `program`, every front matter
                           parses and every kept_as path exists
  index.py --self-test     this script's own tests

Each notes file starts with a front matter block:

  ---
  program: FILE [FILE ...]
  issues: [N, N]
  prints: "one line (a JSON string)"
  kept_as:
    - repo/relative/path
  ---

(`kept_as: []` when nothing is kept as a file).
"""
import glob
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
NOTES = os.path.join(HERE, 'notes')
ROOT = os.path.normpath(os.path.join(HERE, '..', '..'))
SOURCE_EXTS = ('.c', '.cpp', '.py', '.ps1', '.hlsl')
FIELDS = ('program', 'issues', 'prints', 'kept_as')


class NoteError(Exception):
    pass


def parse(text):
    """The front matter of a notes file as a dict; NoteError if malformed."""
    lines = text.split('\n')
    if not lines or lines[0] != '---':
        raise NoteError('does not start with a --- front matter line')
    try:
        end = lines.index('---', 1)
    except ValueError:
        raise NoteError('front matter has no closing ---')
    fm, key = {}, None
    for n, line in enumerate(lines[1:end], 2):
        if line.startswith('  - '):
            if key != 'kept_as' or not isinstance(fm.get(key), list):
                raise NoteError(f'line {n}: a list item outside kept_as')
            fm[key].append(line[4:].strip())
            continue
        m = re.match(r'([a-z_]+): ?(.*)$', line)
        if not m:
            raise NoteError(f'line {n}: not "key: value": {line!r}')
        key, value = m.group(1), m.group(2).strip()
        if key not in FIELDS:
            raise NoteError(f'line {n}: unknown key {key}')
        if key in fm:
            raise NoteError(f'line {n}: {key} given twice')
        if key == 'program':
            fm[key] = value.split()
        elif key == 'issues':
            if not re.fullmatch(r'\[\s*(\d+\s*(,\s*\d+\s*)*)?\]', value):
                raise NoteError(f'line {n}: issues is not a list of numbers')
            fm[key] = [int(x) for x in re.findall(r'\d+', value)]
        elif key == 'prints':
            try:
                fm[key] = json.loads(value)
            except ValueError as e:
                raise NoteError(f'line {n}: prints is not a JSON string: {e}')
            if not isinstance(fm[key], str) or '\n' in fm[key]:
                raise NoteError(f'line {n}: prints is not a one-line string')
        elif key == 'kept_as':
            if value not in ('', '[]'):
                raise NoteError(f'line {n}: kept_as is a list of "  - PATH" lines or []')
            fm[key] = []
    missing = [f for f in FIELDS if f not in fm]
    if missing:
        raise NoteError('missing ' + ', '.join(missing))
    if not fm['program']:
        raise NoteError('program names no file')
    return fm


def load(notes_dir=NOTES):
    """[(name, front matter or NoteError)] for every notes file."""
    out = []
    for path in sorted(glob.glob(os.path.join(notes_dir, '*.md'))):
        name = os.path.basename(path)[:-3]
        with open(path, encoding='utf-8') as f:
            text = f.read()
        try:
            out.append((name, parse(text)))
        except NoteError as e:
            out.append((name, e))
    return out


def sources(folder=HERE):
    """The probe source files of the oracle's folder (not this script)."""
    me = os.path.basename(__file__)
    return sorted(f for f in os.listdir(folder)
                  if f.endswith(SOURCE_EXTS) and f != me
                  and os.path.isfile(os.path.join(folder, f)))


def check(notes, srcs, folder=HERE, root=ROOT):
    """The problems --check reports, as lines."""
    problems, named = [], set()
    for name, fm in notes:
        if isinstance(fm, NoteError):
            problems.append(f'notes/{name}.md: {fm}')
            continue
        for prog in fm['program']:
            hits = [os.path.basename(p) for p in glob.glob(os.path.join(folder, prog))]
            if not hits:
                problems.append(f'notes/{name}.md: program {prog} is not in the folder')
            named.update(hits)
        for path in fm['kept_as']:
            if os.path.isabs(path) or '..' in path.split('/'):
                problems.append(f'notes/{name}.md: kept_as {path} is not a repository path')
            elif not glob.glob(os.path.join(root, path)):
                problems.append(f'notes/{name}.md: kept_as {path} does not exist')
    for src in srcs:
        if src not in named:
            problems.append(f'{src}: no notes file names it in its program line')
    if not notes:
        problems.append('no notes files')
    return problems


def matches(name, fm, word):
    w = word.lower().lstrip('#')
    if w.isdigit() and int(w) in fm['issues']:
        return True
    hay = ' '.join([name] + fm['program'] + [fm['prints']]).lower()
    return w in hay


def show(name, fm):
    issues = ' '.join(f'#{i}' for i in fm['issues'])
    kept = ', '.join(fm['kept_as']) or '-'
    return (f"{name}: {' '.join(fm['program'])} [{issues}]\n"
            f"    {fm['prints']}\n    kept as: {kept}")


def self_test():
    """index.py's own tests: the parser and --check on made-up notes."""
    import tempfile
    good = ('---\nprogram: a.c b.py\nissues: [1, 22]\nprints: "x | y"\n'
            'kept_as:\n  - k/out.txt\n---\n\n# a\n')
    fm = parse(good)
    assert fm == {'program': ['a.c', 'b.py'], 'issues': [1, 22],
                  'prints': 'x | y', 'kept_as': ['k/out.txt']}, fm
    assert parse(good.replace('kept_as:\n  - k/out.txt', 'kept_as: []'))['kept_as'] == []
    for broken in (good[4:], good.replace('issues: [1, 22]', 'issues: 1'),
                   good.replace('"x | y"', 'x | y'), good.replace('program: a.c b.py\n', ''),
                   good.replace('\n---\n\n', '\n\n'), good.replace('prints', 'printz')):
        try:
            parse(broken)
        except NoteError:
            continue
        raise AssertionError(f'parsed: {broken!r}')
    with tempfile.TemporaryDirectory() as root:
        folder = os.path.join(root, 'oracle')
        os.makedirs(os.path.join(folder, 'notes'))
        os.makedirs(os.path.join(root, 'k'))
        for f in ('a.c', 'b.py', 'c.cpp', 'x.hlsl', 'y.hlsl', 'w.yml'):
            open(os.path.join(folder, f), 'w').close()
        open(os.path.join(root, 'k', 'out.txt'), 'w').close()
        with open(os.path.join(folder, 'notes', 'a.md'), 'w') as f:
            f.write(good)
        with open(os.path.join(folder, 'notes', 'h.md'), 'w') as f:
            f.write(good.replace('a.c b.py', '*.hlsl').replace('k/out.txt', 'k/'))
        notes = load(os.path.join(folder, 'notes'))
        srcs = sources(folder)
        assert srcs == ['a.c', 'b.py', 'c.cpp', 'x.hlsl', 'y.hlsl'], srcs
        assert check(notes, srcs, folder, root) == [
            'c.cpp: no notes file names it in its program line']
        os.remove(os.path.join(root, 'k', 'out.txt'))
        probs = check(notes, ['a.c', 'b.py', 'x.hlsl', 'y.hlsl'], folder, root)
        assert probs == ['notes/a.md: kept_as k/out.txt does not exist'], probs
        assert matches('a', notes[0][1], '#22') and matches('a', notes[0][1], 'B.PY')
        assert not matches('a', notes[0][1], '2')
    print('index.py self-test: ok')
    return 0


def main(argv):
    notes = load()
    if argv[1:] == ['--self-test']:
        return self_test()
    if argv[1:] == ['--check']:
        problems = check(notes, sources())
        for p in problems:
            print(p)
        if problems:
            return 1
        print(f'{len(notes)} notes files, {len(sources())} probe sources: whole')
        return 0
    if len(argv) > 2 or (len(argv) == 2 and argv[1].startswith('-')):
        print(__doc__, end='')
        return 2
    word = argv[1] if len(argv) == 2 else None
    for name, fm in notes:
        if isinstance(fm, NoteError):
            print(f'{name}: BROKEN front matter: {fm}')
        elif word is None or matches(name, fm, word):
            print(show(name, fm))
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv))
