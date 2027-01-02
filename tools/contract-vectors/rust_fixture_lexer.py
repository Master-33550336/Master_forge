"""Lossless Rust tokens for the contract fixtures, including forbidden input."""
import re
from typing import NamedTuple


class Token(NamedTuple):
    kind: str
    text: str
    byte: int


_RAW = re.compile(r'(?:br|cr|r)(#*)"')
_QUOTED = re.compile(r"""(?:b|c)?"|b?'""")
_NUMBER = re.compile(
    r'0(?:x[\da-fA-F_]*|o[\d_]*|b[\d_]*)|'
    r'[0-9][0-9_]*(?:\.(?!\.|[^\W\d])[0-9_]*)?(?:[Ee][+-]?[0-9_]*)?', re.ASCII)
_PUNCT = re.compile(r'<<=|>>=|\.\.[.=]|::|->|=>|\.\.|<<|>>|&&|\|\||[+*/%&|^!=<>-]=')


def _identifier_end(text, i):
    if i < len(text) and text[i].isidentifier():
        i += 1
        while i < len(text) and ('x' + text[i]).isidentifier():
            i += 1
    return i


def _block_end(text, i):
    depth = 1
    while i < len(text):
        if text.startswith('/*', i):
            depth += 1
            i += 2
        elif text.startswith('*/', i):
            depth -= 1
            i += 2
            if not depth:
                break
        else:
            i += 1
    return i


def _quoted_end(text, i, quote):
    while i < len(text):
        if text[i] == quote:
            return _identifier_end(text, i + 1)
        i += 2 if text[i] == '\\' else 1
    return len(text)


def _token(text, i):
    c = text[i]
    if c == '\ufeff':
        return 'bom', i + 1
    if c.isspace():
        return 'space', i + 1
    if (i == 0 or (i == 1 and text[0] == '\ufeff')) and text.startswith('#!', i) \
            and not text.startswith('#![', i):
        return 'shebang', text.find('\n', i) if '\n' in text[i:] else len(text)
    if text.startswith('//', i):
        end = text.find('\n', i)
        return 'comment', len(text) if end < 0 else end
    if text.startswith('/*', i):
        return 'comment', _block_end(text, i + 2)
    if raw := _RAW.match(text, i):
        close = '"' + raw[1]
        end = text.find(close, raw.end())
        return 'string', len(text) if end < 0 else _identifier_end(text, end + len(close))
    if c == "'":
        start = i + (3 if text.startswith("'r#", i) else 1)
        end = _identifier_end(text, start)
        if end > start and not text.startswith("'", end):
            return 'lifetime', end
    if quote := _QUOTED.match(text, i):
        delimiter = quote[0][-1]
        kind = 'string' if delimiter == '"' else 'char'
        return kind, _quoted_end(text, quote.end(), delimiter)
    if number := _NUMBER.match(text, i):
        return 'number', _identifier_end(text, number.end())
    if text.startswith('r#', i):
        end = _identifier_end(text, i + 2)
        if end > i + 2:
            return 'raw_ident', end
    end = _identifier_end(text, i)
    if end > i:
        return 'ident', end
    if punct := _PUNCT.match(text, i):
        return 'punct', punct.end()
    if c in ';,.(){}[]@#~?:$=!<>-+*/^%&|':
        return 'punct', i + 1
    return 'unknown', i + 1


def lex(text):
    """Keep every byte. A later malformed literal cannot hide an earlier error."""
    tokens = []
    i = byte = 0
    while i < len(text):
        kind, end = _token(text, i)
        word = text[i:end]
        tokens.append(Token(kind, word, byte))
        byte += len(word.encode())
        i = end
    tokens.append(Token('eof', '', byte))
    return tokens
