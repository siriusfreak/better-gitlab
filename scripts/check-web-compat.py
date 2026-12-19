#!/usr/bin/env python3
"""Fails when page scripts use browser APIs that WebKit (the macOS and Linux web view of OpenIDEA) lacks.

Plugin pages run in WebKit on macOS and Linux and in Chromium (WebView2) on Windows, so code tried only
in Chromium can break on a Mac. Checks crates/ui-kit/web and every plugin's web/ directory.
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
# Generated data, not code.
SKIP = {'i18n-catalog.js', 'icons.js', 'native-icons.js', 'plugin-icons.js'}
BANNED = [
    (r'\brequestIdleCallback\b|\bcancelIdleCallback\b', 'requestIdleCallback is missing in Safari: use setTimeout'),
    (r'\bscheduler\s*\.\s*(postTask|yield)\b', 'scheduler.postTask/yield is missing in Safari'),
    (r'\bnavigation\s*\.\s*(navigate|addEventListener|currentEntry)\b', 'the Navigation API is missing in Safari'),
    (r'\bCloseWatcher\b', 'CloseWatcher is missing in Safari'),
    (r'\bshow(Open|Save)FilePicker\b|\bshowDirectoryPicker\b', 'file pickers are missing in Safari'),
    (r'\bError\.captureStackTrace\b', 'Error.captureStackTrace is V8 only'),
    (r'\bPromise\.try\b', 'Promise.try needs Safari 18.2'),
    (r'\bRegExp\.escape\b', 'RegExp.escape needs Safari 18.2'),
    (r'\bUint8Array\.(fromBase64|fromHex)\b|\.toBase64\(\)|\.toHex\(\)', 'base64/hex typed-array methods need Safari 18.2'),
    (r'\bIterator\.from\b|\.values\(\)\s*\.\s*(map|filter|take|drop|toArray)\(', 'iterator helpers need Safari 18.4'),
    (r'\bnew\s+Float16Array\b', 'Float16Array needs Safari 18.2'),
    (r'\(\?<[=!]', 'regular-expression lookbehind breaks older WebKit'),
    (r'\bcheckVisibility\s*\(', 'checkVisibility needs Safari 17.4'),
    (r'["\']scrollend["\']|\bonscrollend\b', 'the scrollend event is missing in Safari'),
    (r'\bmoveBefore\s*\(', 'moveBefore is missing in Safari'),
    (r'\binterestfor\b|\bcommandfor\b', 'invoker commands/interest are missing in Safari'),
]
BANNED_CSS = [
    (r'\bfield-sizing\s*:', 'field-sizing is missing in Safari'),
    (r'\banchor-name\s*:|\bposition-anchor\s*:|\banchor\(', 'CSS anchor positioning needs Safari 26'),
    (r'@starting-style', '@starting-style needs Safari 17.5'),
    (r'::details-content', '::details-content needs Safari 18.4'),
]


def files():
    dirs = [ROOT / 'crates/ui-kit/web', *sorted((ROOT / 'plugins').glob('*/web'))]
    for directory in dirs:
        for path in sorted(directory.rglob('*')):
            if path.suffix in ('.js', '.css', '.html') and path.name not in SKIP and path.is_file():
                yield path


def strip_comments(text, css):
    if css:
        return re.sub(r'/\*[\s\S]*?\*/', lambda m: '\n' * m.group(0).count('\n'), text)
    text = re.sub(r'/\*[\s\S]*?\*/', lambda m: '\n' * m.group(0).count('\n'), text)
    return re.sub(r'(^|[^:\\\'"])//[^\n]*', r'\1', text)


def main():
    problems = []
    for path in files():
        text = path.read_text(encoding='utf-8')
        rules = BANNED_CSS if path.suffix == '.css' else BANNED + (BANNED_CSS if path.suffix == '.html' else [])
        code = strip_comments(text, path.suffix == '.css')
        for pattern, reason in rules:
            for match in re.finditer(pattern, code):
                line = code.count('\n', 0, match.start()) + 1
                problems.append(f'{path.relative_to(ROOT)}:{line}: {match.group(0)!r}: {reason}')
    for problem in problems:
        print(problem)
    if problems:
        print(f'{len(problems)} WebKit compatibility problem(s)', file=sys.stderr)
        return 1
    print('web pages use only APIs WebKit has')
    return 0


if __name__ == '__main__':
    sys.exit(main())
