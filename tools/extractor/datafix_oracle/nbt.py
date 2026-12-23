"""NBT values in Python for the reference converter: the game's binary and text notations, and JSON.

A compound is a dict (fields in file order), a list a list, a text a str; numbers and arrays keep
their type in `Num` and `Array`.
"""

import json
import math
import re
import struct
from typing import NamedTuple


class Num(NamedTuple):
    kind: str  # "b", "s", "i", "l", "f", "d", or "?" for true / false (a byte in NBT)
    value: float


class Array(NamedTuple):
    kind: str  # "B", "I", "L"
    values: list


NUMBERS = {1: ("b", ">b"), 2: ("s", ">h"), 3: ("i", ">i"), 4: ("l", ">q"), 5: ("f", ">f"), 6: ("d", ">d")}
ARRAYS = {7: ("B", "b"), 11: ("I", "i"), 12: ("L", "q")}
NUMBER_TAGS = {kind: (tag, form) for tag, (kind, form) in NUMBERS.items()} | {"?": (1, ">b")}
ARRAY_TAGS = {kind: (tag, form) for tag, (kind, form) in ARRAYS.items()}


# ---- Binary ----


def tag_of(value) -> int:
    match value:
        case Num(kind, _):
            return NUMBER_TAGS[kind][0]
        case Array(kind, _):
            return ARRAY_TAGS[kind][0]
        case str():
            return 8
        case list():
            return 9
        case dict():
            return 10
    raise ValueError(f"not an NBT value: {value!r}")


def java_utf8(text: str) -> bytes:
    """Java's own UTF-8: a zero on two bytes, characters beyond 16 bits as two surrogates."""
    units = text.encode("utf-16-be", "surrogatepass")
    out = bytearray()
    for i in range(0, len(units), 2):
        c = units[i] << 8 | units[i + 1]
        if 0 < c < 0x80:
            out.append(c)
        elif c < 0x800:
            out += bytes((0xC0 | c >> 6, 0x80 | c & 0x3F))
        else:
            out += bytes((0xE0 | c >> 12, 0x80 | c >> 6 & 0x3F, 0x80 | c & 0x3F))
    return bytes(out)


def java_utf8_text(raw: bytes) -> str:
    text = raw.replace(b"\xc0\x80", b"\0").decode("utf-8", "surrogatepass")
    return text.encode("utf-16-be", "surrogatepass").decode("utf-16-be", "surrogatepass")


def payload(value, out: bytearray) -> None:
    match value:
        case Num(kind, number):
            out += struct.pack(NUMBER_TAGS[kind][1], number)
        case Array(kind, values):
            out += struct.pack(">i", len(values)) + struct.pack(f">{len(values)}{ARRAY_TAGS[kind][1]}", *values)
        case str():
            raw = java_utf8(value)
            out += struct.pack(">H", len(raw)) + raw
        case list():
            tags = {tag_of(v) for v in value}
            tag = tags.pop() if len(tags) == 1 else 10 if tags else 0
            out += struct.pack(">bi", tag, len(value))
            for v in value:
                # A list of several types holds compounds; `{"": v}` stands for any other value.
                wrapped = tag == 10 and (not isinstance(v, dict) or list(v) == [""])
                payload({"": v} if wrapped else v, out)
        case dict():
            for key, v in value.items():
                out.append(tag_of(v))
                payload(key, out)
                payload(v, out)
            out.append(0)


def to_bytes(value, named: bool = False) -> bytes:
    """One unnamed value, or a file's root, whose name is empty."""
    out = bytearray([tag_of(value)]) + (b"\0\0" if named else b"")
    payload(value, out)
    return bytes(out)


class Reader:
    def __init__(self, raw: bytes):
        self.raw, self.at = raw, 0

    def take(self, form: str):
        values = struct.unpack_from(form, self.raw, self.at)
        self.at += struct.calcsize(form)
        return values

    def text(self) -> str:
        (size,) = self.take(">H")
        self.at += size
        return java_utf8_text(self.raw[self.at - size : self.at])

    def value(self, tag: int):
        if tag in NUMBERS:
            kind, form = NUMBERS[tag]
            return Num(kind, *self.take(form))
        if tag in ARRAYS:
            kind, form = ARRAYS[tag]
            (size,) = self.take(">i")
            return Array(kind, list(self.take(f">{size}{form}")))
        if tag == 8:
            return self.text()
        if tag == 9:
            inner, size = self.take(">bi")
            items = [self.value(inner) for _ in range(size)]
            return [v[""] if isinstance(v, dict) and list(v) == [""] else v for v in items]
        if tag == 10:
            fields = {}
            while inner := self.take(">b")[0]:
                key = self.text()
                fields[key] = self.value(inner)
            return fields
        raise ValueError(f"unknown NBT type {tag} at byte {self.at}")


def from_bytes(raw: bytes, named: bool = False):
    """One unnamed value, or a file's root, which has a name."""
    reader = Reader(raw)
    (tag,) = reader.take(">b")
    if named:
        reader.text()
    return reader.value(tag)


# ---- Text ----

WORD = re.compile(r"[\w.+-]+")
SPACE = re.compile(r"\s*")
SUFFIXES = {"b": "b", "s": "s", "l": "l", "f": "f", "d": "d"}
ESCAPES = {"n": "\n", "r": "\r", "t": "\t", "\\": "\\", '"': '"', "'": "'"}


class Text:
    """Reader of `{key: 1b, list: ["a"], longs: [L; 1]}`."""

    def __init__(self, text: str):
        self.text, self.at = text, 0

    def fail(self, what: str):
        line = self.text.count("\n", 0, self.at) + 1
        raise ValueError(f"line {line}: {what} at {self.text[self.at : self.at + 20]!r}")

    def peek(self) -> str:
        self.at = SPACE.match(self.text, self.at).end()
        return self.text[self.at : self.at + 1]

    def eat(self, char: str) -> bool:
        found = self.peek() == char
        self.at += found
        return found

    def need(self, char: str) -> None:
        if not self.eat(char):
            self.fail(f"{char!r} expected")

    def items(self, close: str):
        """Goes from item to item, each followed by a comma except, if wanted, the last."""
        while not self.eat(close):
            yield
            if not self.eat(","):
                self.need(close)
                return

    def quoted(self) -> str:
        quote = self.text[self.at]
        self.at += 1
        out = []
        while (c := self.text[self.at : self.at + 1]) != quote:
            self.at += 1
            if c == "":
                self.fail("text without its closing quote")
            if c == "\\":
                c = self.text[self.at : self.at + 1]
                self.at += 1
                if c == "u":
                    c = chr(int(self.text[self.at : self.at + 4], 16))
                    self.at += 4
                elif c in ESCAPES:
                    c = ESCAPES[c]
                else:
                    self.fail("unknown escape before")
            out.append(c)
        self.at += 1
        # Two escaped surrogates are one character.
        return "".join(out).encode("utf-16-be", "surrogatepass").decode("utf-16-be", "surrogatepass")

    def word(self) -> str:
        if not (found := WORD.match(self.text, self.at)):
            self.fail("value or key expected")
        self.at = found.end()
        return found.group()

    def value(self):
        c = self.peek()
        if self.eat("{"):
            fields = {}
            for _ in self.items("}"):
                key = self.quoted() if self.peek() in ("'", '"') else self.word()
                if key in fields:
                    self.fail(f"second {key!r} before")
                self.need(":")
                fields[key] = self.value()
            return fields
        if self.eat("["):
            if array := re.compile(r"\s*([BIL])\s*;").match(self.text, self.at):
                self.at = array.end()
                values = []
                for _ in self.items("]"):
                    values.append(self.value())
                    if not isinstance(values[-1], Num) or values[-1].kind not in "bil":
                        self.fail("whole number expected before")
                return Array(array.group(1), [v.value for v in values])
            return [self.value() for _ in self.items("]")]
        if c in ("'", '"') and c:
            return self.quoted()
        return scalar(self.word())


def scalar(word: str):
    if word in ("true", "false"):
        return Num("?", int(word == "true"))
    if re.fullmatch(r"[+-]?\d+", word):
        return Num("i", int(word))
    if found := re.fullmatch(r"([+-]?\d+)([bsl])", word, re.IGNORECASE):
        return Num(found.group(2).lower(), int(found.group(1)))
    number = r"[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?"
    if found := re.fullmatch(rf"({number})([fd]?)", word, re.IGNORECASE):
        return Num(found.group(2).lower() or "d", float(found.group(1)))
    return word


def from_text(text: str):
    reader = Text(text)
    value = reader.value()
    if reader.peek():
        reader.fail("end expected")
    return value


def quote(text: str) -> str:
    named = {"\\": "\\\\", '"': '\\"', "\n": "\\n", "\r": "\\r", "\t": "\\t"}
    odd = re.compile(r'[\\"\x00-\x1f\x7f\ud800-\udfff]')
    return '"' + odd.sub(lambda c: named.get(c[0]) or f"\\u{ord(c[0]):04x}", text) + '"'


def number_text(value: Num, strict: bool = True) -> str:
    if not math.isfinite(value.value):
        if strict:
            raise ValueError("an infinite number, or one that is no number, has no text form")
        return str(value.value)
    match value:
        case Num("?", v):
            return "true" if v else "false"
        case Num("i", v):
            return str(v)
        case Num("l", v):
            return f"{v}L"
        case Num("b" | "s", v):
            return f"{v}{value.kind}"
        case Num("d", v):
            return f"{v!r}d"
        case Num("f", v):
            # The shortest text that gives the same 32-bit number back.
            for digits in range(1, 10):
                short = float(f"{v:.{digits}g}")
                if struct.pack(">f", short) == struct.pack(">f", v):
                    return f"{short!r}f"
            return f"{v!r}f"
    raise ValueError(f"not a number: {value!r}")


def one_line(value, strict: bool = True) -> str:
    """`strict` refuses a number the text notation cannot hold."""
    match value:
        case Num():
            return number_text(value, strict)
        case Array(kind, values):
            return f"[{kind};" + ", ".join(f" {v}" if i == 0 else str(v) for i, v in enumerate(values)) + "]"
        case str():
            return quote(value)
        case list():
            return "[" + ", ".join(one_line(v, strict) for v in value) + "]"
        case dict():
            return "{" + ", ".join(f"{key_text(k)}: {one_line(v, strict)}" for k, v in value.items()) + "}"
    raise ValueError(f"not an NBT value: {value!r}")


def key_text(key: str) -> str:
    return key if re.fullmatch(r"[A-Za-z0-9_.+-]+", key) else quote(key)


def to_text(value, indent: int = 0, width: int = 100) -> str:
    """The value on one line when it fits, one field or item per line otherwise."""
    line = one_line(value)
    if len(line) + indent <= width or not value or not isinstance(value, (list, dict)):
        return line
    pad = " " * (indent + 4)
    if isinstance(value, dict):
        inner = [f"{pad}{key_text(k)}: {to_text(v, indent + 4, width)}" for k, v in value.items()]
        return "{\n" + ",\n".join(inner) + "\n" + " " * indent + "}"
    return "[\n" + ",\n".join(pad + to_text(v, indent + 4, width) for v in value) + "\n" + " " * indent + "]"


# ---- JSON ----


def to_json(value) -> str:
    def plain(v):
        match v:
            case Num("?", number):
                return bool(number)
            case Num(_, number):
                return number
            case dict():
                return {k: plain(x) for k, x in v.items()}
            case list():
                return [plain(x) for x in v]
            case str():
                return v
        raise ValueError(f"no JSON form for {v!r}")

    return json.dumps(plain(value), ensure_ascii=False, allow_nan=False)


def from_json(text: str):
    def typed(v):
        match v:
            case bool():
                return Num("?", int(v))
            case int():
                return Num("i" if -(1 << 31) <= v < 1 << 31 else "l", v)
            case float():
                return Num("d", v)
            case dict():
                return {k: typed(x) for k, x in v.items()}
            case list():
                return [typed(x) for x in v]
            case str():
                return v
        raise ValueError(f"no NBT form for {v!r}")

    return typed(json.loads(text))
