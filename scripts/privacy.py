#!/usr/bin/env python3
"""Nothing personal in the public repo: run before each commit and push.

Checks the files as they are (git grep) and what the commits not yet on
origin add, and their messages. Exits 1 and prints each hit; 0 when clean.

    python3 scripts/privacy.py            # commits on no origin branch
    python3 scripts/privacy.py A..B       # these commits instead

Each word's last letter is in brackets: it matches the same, but this file
does not match itself.
"""
import re
import subprocess
import sys

# Anywhere in the repo, binary files too: home paths, real machine, agent
# and project names, Tailscale hosts and addresses (any in 100.64.0.0/10
# but the examples the tests use).
EVERYWHERE = r'(/User[s]/che[n]|/home/che[n]|workmachin[e]|echoni[l]|tailscale\.[a-z0-9-]+|\bcind[y]\b|\ble[o]\b|\bott[o]\b|\bopen-je[v]\b|\bstrat[a]\b|\bninfe[r]\b|\b(?!100\.64\.0\.[01]\b|100\.101\.102\.103\b|100\.127\.255\.254\b)100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}\b)'
EVERYWHERE_IN = ['.']
# In the documents only: the owner's name, machines, account, any home.
DOCS = r'(\bche[n]\b|mac ?min[i]|\bubunt[u]\b|chen9[z]/|/User[s]/|qwe[n])'
DOCS_IN = ['docs/', 'AGENTS.md', 'README.md', 'GLOSSARY.md']
# Anywhere in what the commits add: a token that is not a test's.
TOKEN = r'tok-(?!synthetic)[a-z0-9]{8,}'


def git(*args):
    return subprocess.run(['git', *args], capture_output=True, text=True, check=False).stdout


def added(commits, paths):
    """The lines `commits` add to `paths`, with the commit each is from."""
    commit = None
    for line in git('log', '-p', '--format=commit %h', *commits, '--', *paths).splitlines():
        if line.startswith('commit '):
            commit = line[7:]
        elif line.startswith('+') and not line.startswith('+++'):
            yield commit, line[1:]
    # A binary file's diff shows none of it: read it whole.
    for line in git('log', '--numstat', '--diff-filter=AM', '--format=commit %h', *commits, '--', *paths).splitlines():
        if line.startswith('commit '):
            commit = line[7:]
        elif line.startswith('-\t-\t'):
            blob = subprocess.run(['git', 'show', f'{commit}:{line[4:]}'], capture_output=True, check=False).stdout
            yield commit, f'{line[4:]}: ' + blob.decode('utf-8', 'replace')


def around(line, m):
    """What matched, with a little of the line on each side."""
    return ' '.join(line[max(0, m.start() - 60):m.end() + 60].split())


def main():
    commits = sys.argv[1:] or ['HEAD', '--not', '--remotes=origin']
    hits = []
    for pattern, paths in [(EVERYWHERE, EVERYWHERE_IN), (DOCS, DOCS_IN)]:
        hits += ['now ' + l for l in git('grep', '-inP', pattern, '--', *paths).splitlines()]
        found = re.compile(pattern, re.I)
        hits += [f'{c} adds: {around(l, m)}' for c, l in added(commits, paths) if (m := found.search(l))]
    token = re.compile(TOKEN, re.I)
    hits += [f'{c} adds a token: {around(l, m)}' for c, l in added(commits, []) if (m := token.search(l))]
    everything = re.compile(f'{EVERYWHERE}|{DOCS}|{TOKEN}', re.I)
    for line in git('log', '--format=%h %s%n%b', *commits).splitlines():
        if everything.search(line):
            hits.append(f'message: {line[:160]}')
    for hit in hits:
        print(hit)
    print(f'{len(hits)} hits' if hits else 'nothing personal')
    sys.exit(1 if hits else 0)


if __name__ == '__main__':
    main()
