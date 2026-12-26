"""Compare `fgx run` with the same programs built by `fgx build --exe`, on
random programs.

    python tools/fuzz/programs.py [first seed] [how many] [path/to/fgx]

Each seed gives one typed program: variables of fifteen types, changed, lent,
given away, and reused in blocks, loops, matches, and closures. Both ways must
print the same and end the same, and the memory check the runtime has for this
must find nothing left. A program that disagrees is kept, with its C, in a
folder that is named at the end; the others are removed.

A few programs are refused by the checker, most for using a list after giving
it away, which the generator does not keep track of. They are counted as such.
"""

import collections
import concurrent.futures
import pathlib
import random
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
EXE = ".exe" if sys.platform == "win32" else ""

HEAD = '''struct Rec:
    n: i64
    s: str
    xs: Vec[i64]
    o: Option[str]


struct Pair[A, B]:
    a: A
    b: B


enum Kind:
    Nothing
    One(i64)
    Two(str, Vec[str])


fn kind_of(n: i64, s: str) -> Kind effects [alloc]:
    if n % 3 == 0:
        return Kind::Nothing
    if n % 3 == 1:
        return Kind::One(n)
    return Kind::Two(s, [s, s + "'"])


fn tell(k: &Kind) -> str:
    match k:
        case Kind::Nothing:
            return "-"
        case Kind::One(n):
            return f"{n}"
        case Kind::Two(s, more):
            return s + more.join("&")


fn touch(r: &mut Rec, by: i64) -> i64 effects [alloc]:
    r.n = (r.n + by) % 1000
    r.xs.push(by)
    r.s += "."
    return r.n


fn eat(xs: Vec[str], more: str) -> Vec[str] effects [alloc]:
    xs.push(more)
    if xs.len > 6:
        xs.remove(0)
    return xs


fn peek(r: &Rec) -> str:
    return f"{r.n}{r.s}{r.xs.len}"


fn safe(xs: &[i64], i: i64) -> Option[i64]:
    if xs.len == 0:
        return None
    return Some(xs[usize(abs(i)) % xs.len])


fn chain(xs: &[i64], i: i64) -> Option[str]:
    let a: i64 = safe(xs, i)?
    let label: str = f"<{a}>"
    let b: i64 = safe(xs, a)?
    return Some(label + f"{b}")


fn grow(m: &mut Map[str, Vec[i64]], k: str, v: i64) -> void effects [alloc]:
    let l: Vec[i64] = m.get_or(k, [])
    l.push(v)
    m.set(k, l)


fn say(s: str) -> i64 effects [io.write]:
    print(s + ";")
    return i64(s.len)


fn main() -> void effects [io.write, alloc]:
'''

LIST, WORDS, MAP, LISTS = "Vec[i64]", "Vec[str]", "Map[str, i64]", "Map[str, Vec[i64]]"
MAYBE, PAIR, TUPLE = "Option[i64]", "Pair[str, f64]", "(i64, str)"
TYPES = ["i64", "i32", "u8", "f64", "str", "bool"]
TYPES += [LIST, WORDS, MAP, LISTS, MAYBE, PAIR, TUPLE, "Rec", "Kind"]
COPIED = {"i64", "i32", "u8", "f64", "str", "bool", TUPLE}


class Generator:
    def __init__(self, seed):
        self.random = random.Random(seed)
        self.count = 0
        self.scopes = [{}]
        self.lines = []
        self.indent = 1

    # Names

    def visible(self):
        """Each variable in sight, with its type and whether it may change."""
        names = {}
        for scope in self.scopes:
            names.update(scope)
        return names

    def variable(self, ty, changed=False):
        found = [
            name
            for name, (own, may_change) in self.visible().items()
            if own == ty and (may_change or not changed)
        ]
        return self.random.choice(found) if found else None

    def line(self, text):
        self.lines.append("    " * self.indent + text)

    def one_of(self, *makers):
        return self.random.choice([maker for maker in makers if maker])()

    # Expressions

    def value(self, ty, depth=0):
        """An expression of a type; past a depth, a small one."""
        name = self.variable(ty)
        if name and self.random.random() < (0.35 if depth < 3 else 0.8):
            return name if ty in COPIED else name + ".clone()"
        make = {
            "i64": self.whole,
            "i32": self.narrow,
            "u8": self.byte,
            "f64": self.fraction,
            "str": self.text,
            "bool": self.truth,
            LIST: self.numbers,
            WORDS: self.words,
            MAYBE: self.maybe,
        }.get(ty)
        inner = lambda own: self.value(own, depth + 1)
        if make:
            return make(depth >= 4, inner)
        if ty == MAP:
            entries = [
                f"{self.value('str', 4)}: {self.value('i64', 4)}"
                for _ in range(self.random.randint(1, 3))
            ]
            return "{" + ", ".join(entries) + "}"
        if ty == LISTS:
            return "{" + f"{self.value('str', 4)}: {self.value(LIST, 3)}" + "}"
        if ty == "Rec":
            note = self.random.choice(["None", f"Some({inner('str')})"])
            return f"Rec({inner('i64')}, {inner('str')}, {inner(LIST)}, {note})"
        if ty == PAIR:
            return f"Pair({inner('str')}, {inner('f64')})"
        if ty == TUPLE:
            return f"({inner('i64')}, {inner('str')})"
        return f"kind_of({inner('i64')}, {inner('str')})"

    def whole(self, small, inner):
        number = self.random.randint
        if small:
            return str(number(0, 50))
        record, changing = self.variable("Rec"), self.variable("Rec", True)
        counts, pair = self.variable(MAP) or '{"a": 1}', self.variable(TUPLE)
        sign = self.random.choice("+-")
        return self.one_of(
            lambda: str(number(0, 50)),
            lambda: f"({inner('i64')} {sign} {inner('i64')}) % {number(5, 2000)}",
            lambda: f"{inner('i64')} * {number(2, 9)} % 997",
            lambda: f"i64({self.variable(LIST) or '[1]'}.len)",
            lambda: f"i64({inner('u8')})",
            lambda: f"i64({inner('f64')})",
            lambda: f"{inner(MAYBE)}.unwrap_or({inner('i64')})",
            lambda: f"({inner('i64')} if {inner('bool')} else {inner('i64')})",
            lambda: f"{inner('str')}.to_int().unwrap_or(-3)",
            lambda: f"say({inner('str')})",
            lambda: f"max({inner('i64')}, {inner('i64')})",
            lambda: f"{inner(LIST)}.fold(0, |a: i64, x: i64| (a * 3 + x) % 10007)",
            lambda: f"{inner(LIST)}.sum() % 1009",
            lambda: f"{counts}.get_or({inner('str')}, 0)",
            record and (lambda: f"{record}.n"),
            record and (lambda: f"i64({record}.xs.len)"),
            changing and (lambda: f"touch({changing}, {inner('i64')})"),
            changing and (lambda: f"touch({changing}, {inner('i64')})"),
            pair and (lambda: f"{pair}.0"),
        )

    def narrow(self, small, inner):
        number = self.random.randint
        if small:
            return str(number(0, 99))
        return self.one_of(
            lambda: str(number(0, 99)),
            lambda: f"i32({inner('i64')} % 100000)",
            lambda: f"({inner('i32')} % 1000 + {number(0, 9)})",
        )

    def byte(self, small, inner):
        number = self.random.randint
        if small:
            return str(number(0, 255))
        return self.one_of(
            lambda: str(number(0, 255)),
            lambda: f"u8(abs({inner('i64')}) % 256)",
            lambda: f"({inner('u8')} {self.random.choice('&|^')} {number(0, 255)})",
        )

    def fraction(self, small, inner):
        choice = self.random.choice
        if small:
            return str(choice([0.5, 2, 1, 3.25, 10, 0.1]))
        return self.one_of(
            lambda: str(choice([0.5, 2, 1, 3.25, 10, 0.1])),
            lambda: f"({inner('f64')} {choice('+-*')} {inner('f64')})",
            lambda: f"{inner('f64')} / {choice([2, 4, 3, 0.5])}",
            lambda: f"f64({inner('i64')})",
            lambda: f"round({inner('f64')})",
        )

    def truth(self, small, inner):
        choice = self.random.choice
        if small:
            return choice(["true", "false"])
        orders = ["<", ">", "==", "!=", "<=", ">="]
        return self.one_of(
            lambda: choice(["true", "false"]),
            lambda: f"({inner('i64')} {choice(orders)} {inner('i64')})",
            lambda: f"({inner('str')} {choice(orders)} {inner('str')})",
            lambda: f"({inner('bool')} && {inner('bool')})",
            lambda: f"({inner('bool')} || {inner('bool')})",
            lambda: f"!{inner('bool')}",
            lambda: f"({inner(LIST)} == {inner(LIST)})",
            lambda: f"({inner('Kind')} == {inner('Kind')})",
            lambda: f"{inner(WORDS)}.contains({inner('str')})",
            lambda: f"{inner(MAYBE)}.is_some()",
            lambda: f"{inner(LIST)}.any(|x: i64| x > {self.random.randint(0, 40)})",
        )

    def text(self, small, inner):
        words = ["a", "b c", "žē", "", "42", "x,y,z", "-7", "Hello", "🦊"]
        literal = lambda: f'"{self.random.choice(words)}"'
        if small:
            return literal()
        record, pair = self.variable("Rec"), self.variable(PAIR)
        both = self.variable(TUPLE)
        return self.one_of(
            literal,
            lambda: f"({inner('str')} + {inner('str')})",
            lambda: f"({inner('str')} if {inner('bool')} else {inner('str')})",
            lambda: f'f"{{{self.unquoted("i64")}}}:{{{self.unquoted("str")}}}"',
            lambda: f"{inner('str')}.to_upper()",
            lambda: f"{inner('str')}.trim()",
            lambda: f"{inner('str')}.reverse()",
            lambda: f'{inner("str")}.replace("a", {inner("str")})',
            lambda: f'{inner(WORDS)}.join("-")',
            lambda: f"{inner(WORDS)}.last().unwrap_or({inner('str')})",
            lambda: f"{inner(LIST)}.to_json()",
            lambda: f"tell({inner('Kind')})",
            lambda: f"chain({inner(LIST)}, {inner('i64')}).unwrap_or({inner('str')})",
            record and (lambda: f"{record}.s"),
            record and (lambda: f"peek({record})"),
            record and (lambda: f"{record}.o.unwrap_or({inner('str')})"),
            pair and (lambda: f"{pair}.a"),
            both and (lambda: f"{both}.1"),
        )

    def unquoted(self, ty):
        """An expression a format string can hold without escapes."""
        for _ in range(20):
            made = self.value(ty, 3)
            if not set(made) & set('"{|'):
                return made
        return "1" if ty == "i64" else "true"

    def numbers(self, small, inner):
        number = self.random.randint
        items = lambda: ", ".join(self.value("i64", 4) for _ in range(number(1, 4)))
        if small:
            return f"[{items()}]"
        record, counts = self.variable("Rec"), self.variable(MAP)
        held = self.variable("i64")
        return self.one_of(
            lambda: f"[{items()}]",
            lambda: "range(0, 4)",
            lambda: f"{inner(LIST)}.map(|x: i64| x * {number(1, 5)} % 100)",
            lambda: f"{inner(LIST)}.filter(|x: i64| x % 2 == {number(0, 1)})",
            lambda: f"{inner(LIST)}.sorted()",
            lambda: f"{inner(LIST)}.concat({inner(LIST)}).reversed()",
            lambda: f"{inner(WORDS)}.map(|w: str| i64(w.len))",
            record and (lambda: f"{record}.xs.clone()"),
            counts and (lambda: f"{counts}.values()"),
            held and (lambda: f"{inner(LIST)}.map(|x: i64| (x + {held}) % 50)"),
        )

    def words(self, small, inner):
        number = self.random.randint
        items = lambda: ", ".join(self.value("str", 4) for _ in range(number(1, 3)))
        if small:
            return f"[{items()}]"
        held = self.variable("str")
        return self.one_of(
            lambda: f"[{items()}]",
            lambda: f'{inner("str")}.split(",")',
            lambda: f"{inner('str')}.chars()",
            lambda: f"eat({inner(WORDS)}, {inner('str')})",
            lambda: f'{inner(LIST)}.map(|x: i64| f"{{x}}")',
            lambda: f"{inner(WORDS)}.sorted()",
            held and (lambda: f"{inner(WORDS)}.map(|x: str| x + {held})"),
        )

    def maybe(self, small, inner):
        if small:
            return "Some(4)"
        return self.one_of(
            lambda: f"Some({inner('i64')})",
            lambda: f"{inner(LIST)}.first()",
            lambda: f"{inner(LIST)}.max()",
            lambda: f"{inner(LIST)}.find(|x: i64| x > 9)",
            lambda: f"safe({inner(LIST)}, {inner('i64')})",
            lambda: f"{inner('str')}.to_int()",
        )

    # Statements

    def new_name(self, start):
        self.count += 1
        return f"{start}{self.count}"

    def let(self):
        ty, name = self.random.choice(TYPES), self.new_name("v")
        if self.random.random() < 0.12 and self.visible():
            # In a block, a name from outside it, for a variable of its own.
            name = self.random.choice(list(self.visible()))
        if name in self.scopes[-1]:
            name = self.new_name("w")
        self.line(f"let {name}: {ty} = {self.value(ty)}")
        self.scopes[-1][name] = (ty, True)

    def block(self, statements, bound=()):
        self.indent += 1
        self.scopes.append({name: (ty, False) for name, ty in bound})
        for _ in range(statements):
            self.statement()
        self.scopes.pop()
        self.indent -= 1

    def guarded(self, test, then):
        return f"if {test}:\n{'    ' * (self.indent + 1)}{then}"

    def change(self):
        """Change something in sight where it is."""
        number, some = self.random.randint, lambda ty: self.value(ty, 2)
        made = []
        if name := self.variable(LIST, True):
            made += [
                f"{name}.push({some('i64')})",
                f"{name}.sort()",
                f"{name}.reverse()",
                f"{name}.extend({some(LIST)})",
                f"{name}.sort_by(|a: i64, b: i64| a % 7 < b % 7)",
                f"println({name}.pop().unwrap_or(0))",
                self.guarded(f"{name}.len > 0", f"{name}[{name}.len - 1] += {some('i64')}"),
                self.guarded(f"{name}.len > 40", f"{name}.clear()"),
            ]
        if name := self.variable(WORDS, True):
            made += [
                f"{name}.push({some('str')})",
                f"{name} = eat({name}, {some('str')})",
                self.guarded(f"{name}.len > 1", f"{name}[0] += {name}[1]"),
                self.guarded(f"{name}.len > 0", f"{name}.swap(0, {name}.len - 1)"),
            ]
        if name := self.variable(MAP, True):
            made += [
                f"{name}.set({some('str')}, {some('i64')})",
                f"println({name}.remove({some('str')}).is_some())",
            ]
        if name := self.variable("Rec", True):
            made += [
                f"{name}.xs.push({some('i64')})",
                f"{name}.s += {some('str')}",
                f"{name}.n = {some('i64')}",
                f"{name}.o = Some({some('str')})",
                f"{name}.xs = {some(LIST)}",
                f"println(touch({name}, {some('i64')}))",
            ]
        if name := self.variable("str", True):
            made += [
                f"{name} += {some('str')}",
                self.guarded(f"{name}.len > 200", f'{name} = "cut"'),
            ]
        if name := self.variable(LISTS, True):
            made.append(f"grow({name}, {some('str')}, {some('i64')})")
        if name := self.variable(TUPLE, True):
            made += [f"{name}.0 += {number(1, 9)}", f"{name}.1 += {some('str')}"]
        if name := self.variable("i64", True):
            made += [
                f"{name} = ({name} + {some('i64')}) % 5000",
                f"{name} -= {number(1, 9)}",
            ]
        if made:
            self.line(self.random.choice(made))
        else:
            self.let()

    def assign(self):
        ty = self.random.choice([ty for ty in TYPES if ty not in (LISTS, PAIR, TUPLE)])
        name = self.variable(ty, True)
        if name:
            self.line(f"{name} = {self.value(ty)}")
        else:
            self.let()

    def branch(self):
        few = lambda: self.random.randint(1, 3)
        self.line(f"if {self.value('bool')}:")
        self.block(few())
        if self.random.random() < 0.6:
            self.line("else:")
            self.block(few())

    def loop(self):
        few, name = self.random.randint(1, 3), self.new_name("x")
        kind = self.random.random()
        if kind < 0.3:
            self.line(f"for {name}: i64 in 0 .. {self.random.randint(1, 4)}:")
            bound = [(name, "i64")]
        elif kind < 0.7:
            ty = self.random.choice(["i64", "str"])
            self.line(f"for {name} in {self.value(f'Vec[{ty}]', 2)}:")
            bound = [(name, ty)]
        else:
            self.line(f"for k{name}, {name} in {self.value(MAP, 2)}:")
            bound = [(name, "i64"), (f"k{name}", "str")]
        self.block(few, bound)
        if self.random.random() < 0.4:
            way_out = self.random.choice(["break", "continue"])
            self.lines.append("    " * (self.indent + 1) + way_out)

    def match(self):
        name = self.new_name("b")
        if self.random.random() < 0.5:
            self.line(f"match {self.value(MAYBE, 1)}:")
            arms = [(f"Some({name})", [(name, "i64")]), ("None", [])]
        else:
            self.line(f"match {self.value('Kind', 1)}:")
            arms = [
                (f"Kind::Two(p{name}, q{name})", [(f"p{name}", "str")]),
                (f"Kind::One({name})", [(name, "i64")]),
                ("_", []),
            ]
        self.indent += 1
        for pattern, bound in arms:
            self.line(f"case {pattern}:")
            self.block(self.random.randint(1, 2), bound)
        self.indent -= 1

    def statement(self):
        kind = self.random.random()
        if kind < 0.3:
            self.let()
        elif kind < 0.42:
            self.assign()
        elif kind < 0.62:
            self.change()
        elif kind < 0.74:
            ty = self.random.choice(["i64", "str", "f64", "bool"])
            self.line(f"println({self.value(ty)})")
        elif self.indent > 4:
            self.let()
        elif kind < 0.82:
            self.branch()
        elif kind < 0.92:
            self.loop()
        else:
            self.match()

    def program(self):
        for _ in range(self.random.randint(14, 30)):
            self.statement()
        for name in self.scopes[0]:
            self.line(f"println({name}.to_json())")
        return HEAD + "\n".join(self.lines) + "\n"


def said(output):
    text = lambda data: data.decode("utf-8", "replace").replace("\r", "")
    return text(output.stdout), text(output.stderr).strip(), output.returncode


def compare(fgx, folder, seed):
    """What became of one seed's program, and a line about it."""
    run = lambda *command: said(subprocess.run(command, capture_output=True, timeout=60))
    source = folder / f"p{seed}.fgx"
    source.write_bytes(Generator(seed).program().encode("utf-8"))
    program, code = source.with_suffix(EXE or ".out"), source.with_suffix(".c")
    checked = run(fgx, "check", str(source))
    if checked[2]:
        source.unlink()
        return "refused by the checker", ""
    wrote = run(fgx, "build", str(source), "--exe", "--emit", "c", "--out", str(program))
    if wrote[2]:
        return "NOT BUILT", wrote[1]
    flags = ["-std=gnu11", "-O1", "-w", "-ffp-contract=off", "-DFGX_CHECK_MEMORY"]
    libraries = ["-lm"] + (["-lshell32", "-Wl,--stack,67108864"] if EXE else [])
    compiled = run("gcc", *flags, str(code), "-o", str(program), *libraries)
    if compiled[2]:
        return "C REFUSED", compiled[1][:600]
    theirs, ours = run(fgx, "run", str(source)), run(str(program))
    error, _, left = ours[1].rpartition("memory: ")
    ours = (ours[0], error.strip(), ours[2])
    if theirs != ours:
        lines = zip(theirs[0].splitlines(), ours[0].splitlines())
        apart = next(((a, b) for a, b in lines if a != b), (theirs[1:], ours[1:]))
        return "DIFFERENT", f"run {apart[0]} / built {apart[1]}"
    if not theirs[2] and left != "0 left":
        return "MEMORY", left
    for file in (source, program, code):
        file.unlink()
    return "same", ""


def main():
    first = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 200
    fgx = sys.argv[3] if len(sys.argv) > 3 else str(ROOT / "target" / "release" / f"fgx{EXE}")
    folder = pathlib.Path(tempfile.mkdtemp(prefix="fgx_fuzz_"))
    results, wrong = collections.Counter(), []
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        seeds = range(first, first + count)
        for seed, (verdict, detail) in zip(seeds, pool.map(lambda s: compare(fgx, folder, s), seeds)):
            results[verdict] += 1
            if detail:
                wrong.append(f"seed {seed}: {verdict}: {detail}")
    print(", ".join(f"{count} {verdict}" for verdict, count in results.most_common()))
    if wrong:
        print("\n".join(wrong[:20]))
        raise SystemExit(f"kept in {folder}")
    folder.rmdir()


if __name__ == "__main__":
    main()
