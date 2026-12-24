"""Describes the variables of a Python session, and shows parts of tables. It never changes anything.

Belongs to chevron_session.py, which loads it when Chevron asks for the first time. What it finds goes to
Chevron's window only.
"""

import itertools
import sys
import types

MOST_COLUMNS = 300
EMPTY = "\x1f"


def cell(text):
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\r", "\\r").replace("\n", "\\n")


def brief(value, deep=False):
    """A few words for simple values. Printing anything else could take long, or do something."""
    kind = type(value)
    if value is None or kind in (bool, int, float, complex):
        return "a large number" if kind is int and value.bit_length() > 200 else repr(value)
    if kind in (str, bytes):
        return repr(value[:80]) + ("…" if len(value) > 80 else "")
    if deep:
        return kind.__name__
    if kind in (list, tuple, set, frozenset, dict):
        return ", ".join(brief(v, True) for v in itertools.islice(value, 6)) + (", …" if len(value) > 6 else "")
    return ""


def shown(value):
    """A value the way a table shows it."""
    if value is None:
        return EMPTY
    if isinstance(value, float):
        return EMPTY if value != value else f"{value:.10g}"
    text = str(value)
    if text in ("NaT", "<NA>") and type(value).__module__.startswith("pandas"):
        return EMPTY
    return text[:200]


# ---- Three kinds of tables


class Pandas:
    def __init__(self, value):
        self.pd = sys.modules["pandas"]
        frame = value.to_frame() if isinstance(value, self.pd.Series) else value
        index = frame.index
        plain = isinstance(index, self.pd.RangeIndex) and index.start == 0 and index.step == 1
        levels = []
        if not plain:
            levels = [(str(index.names[k] or "index"), self.pd.Series(index.get_level_values(k).array)) for k in range(index.nlevels)]
        self.count = len(frame)
        self.all = len(levels) + frame.shape[1]
        self.names = [name for name, _ in levels] + [str(c) for c in frame.columns[:MOST_COLUMNS]]
        self.parts = [part for _, part in levels] + [frame.iloc[:, j] for j in range(min(frame.shape[1], MOST_COLUMNS))]

    def kind(self, j):
        kind = self.parts[j].dtype
        types = self.pd.api.types
        return str(kind), types.is_numeric_dtype(kind) and not types.is_bool_dtype(kind)

    def take(self, j, rows):
        return self.parts[j].iloc[rows].tolist()

    def order(self, j, down):
        part = self.pd.Series(self.parts[j].array)
        try:
            part = part.sort_values(ascending=not down, kind="stable", na_position="last")
        except TypeError:
            # Numbers and words in one column have no order of their own.
            part = part.astype(str).sort_values(ascending=not down, kind="stable")
        return part.index.to_numpy()

    def holds(self, j, text):
        part = self.parts[j]
        found = part.astype(str).str.contains(text, case=False, regex=False)
        return (found.fillna(False).to_numpy(dtype=bool) & part.notna().to_numpy(dtype=bool)).tolist()

    def about(self, j):
        part = self.parts[j]
        missing = int(part.isna().sum())
        if self.kind(j)[1]:
            return missing, [("Smallest", part.min()), ("Mean", part.mean()), ("Median", part.median()), ("Largest", part.max())], None
        counts = part.astype(str)[part.notna()].value_counts()
        return missing, [(str(k), int(n)) for k, n in counts.head(6).items()], len(counts)


class Polars:
    def __init__(self, value):
        self.pl = sys.modules["polars"]
        frame = value.to_frame() if isinstance(value, self.pl.Series) else value
        self.count, self.all = frame.shape
        self.names = [str(c) for c in frame.columns[:MOST_COLUMNS]]
        self.parts = [frame.to_series(j) for j in range(min(frame.shape[1], MOST_COLUMNS))]

    def kind(self, j):
        kind = self.parts[j].dtype
        return str(kind), kind.is_numeric()

    def take(self, j, rows):
        return self.parts[j].gather([int(i) for i in rows]).to_list()

    def order(self, j, down):
        return self.parts[j].arg_sort(descending=down, nulls_last=True).to_list()

    def holds(self, j, text):
        part = self.parts[j].cast(self.pl.String, strict=False).str.to_lowercase()
        return part.str.contains(text.lower(), literal=True).fill_null(False).to_list()

    def about(self, j):
        part = self.parts[j]
        missing = part.null_count()
        if self.kind(j)[1]:
            return missing, [("Smallest", part.min()), ("Mean", part.mean()), ("Median", part.median()), ("Largest", part.max())], None
        counts = part.drop_nulls().cast(self.pl.String, strict=False).value_counts(sort=True)
        return missing, counts.head(6).rows(), counts.height


class Numpy:
    def __init__(self, value):
        self.np = sys.modules["numpy"]
        self.value = value.reshape(-1, 1) if value.ndim == 1 else value
        self.count, self.all = self.value.shape
        self.names = [str(j) for j in range(min(self.all, MOST_COLUMNS))] if value.ndim == 2 else ["value"]

    def kind(self, j):
        return str(self.value.dtype), self.value.dtype.kind in "iufc"

    def take(self, j, rows):
        return self.value[self.np.asarray(rows, dtype=int), j].tolist()

    def order(self, j, down):
        part = self.value[:, j]
        found = self.np.argsort(part, kind="stable")
        if down:
            found = found[::-1]
        if self.value.dtype.kind == "f":
            gone = self.np.isnan(part[found])
            found = self.np.concatenate([found[~gone], found[gone]])
        return found

    def holds(self, j, text):
        return [text.lower() in shown(v).lower() for v in self.value[:, j].tolist()]

    def about(self, j):
        part = self.value[:, j]
        if self.value.dtype.kind in "iuf":
            gone = self.np.isnan(part)
            rest = part[~gone]
            facts = []
            if rest.size:
                facts = [("Smallest", rest.min()), ("Mean", rest.mean()), ("Median", self.np.median(rest)), ("Largest", rest.max())]
            return int(gone.sum()), [(what, fact.item()) for what, fact in facts], None
        names, counts = self.np.unique(part.astype(str), return_counts=True)
        best = self.np.argsort(-counts, kind="stable")[:6]
        return 0, [(str(names[i]), int(counts[i])) for i in best], len(names)


def loaded(name, *parts):
    found = (getattr(sys.modules.get(name), part, None) for part in parts)
    return tuple(part for part in found if part is not None)


def table_of(value):
    """The right way to look into it, or None. Nothing is imported for this."""
    if isinstance(value, loaded("pandas", "DataFrame", "Series")):
        return Pandas
    if isinstance(value, loaded("polars", "DataFrame", "Series")):
        return Polars
    if isinstance(value, loaded("numpy", "ndarray")) and value.ndim in (1, 2) and value.dtype.names is None:
        return Numpy
    return None


# ---- What Chevron asks for


def describe(name, value):
    """Its sort, type, size, a few values and the names of its columns."""
    kind = type(value)
    if table_of(value):
        shape = value.shape
        if len(shape) == 1:
            return "values", kind.__name__, f"{shape[0]:,}", str(value.dtype), []
        columns = getattr(value, "columns", None)
        names = [] if columns is None else [str(c) for c in columns[:MOST_COLUMNS]]
        return "table", kind.__name__, f"{shape[0]:,} × {shape[1]:,}", ", ".join(names[:12]), names
    if isinstance(value, (types.FunctionType, types.BuiltinFunctionType)):
        code = getattr(value, "__code__", None)
        given = ", ".join(code.co_varnames[: code.co_argcount + code.co_kwonlyargcount]) if code else "…"
        return "function", "function", "", f"{name}({given})", []
    if isinstance(value, type):
        return "function", "class", "", "", []
    size = f"{len(value):,}" if kind in (list, tuple, set, frozenset, dict, str) else ""
    return "value", kind.__name__, size, brief(value), []


def names(space):
    lines = []
    for name, value in list(space.items()):
        if name.startswith(("_", ".")) or isinstance(value, types.ModuleType) or type(value).__module__ == "__future__":
            continue
        try:
            sort, kind, size, preview, columns = describe(name, value)
        except Exception:
            sort, kind, size, preview, columns = "value", type(value).__name__, "", "", []
        fields = [sort, name, kind, size, preview[:200], "\x1f".join(columns)]
        lines.append("\t".join(cell(f) for f in fields))
    return "\n".join(lines)


# The table on show, so that going on in it does not sort it again.
looking = {}


def look_at(value, by=-1, down=False, holding=""):
    if looking.get("value") is not value:
        view = table_of(value)
        if view is None:
            raise ValueError("This is not a table any more")
        looking.clear()
        looking.update(value=value, view=view(value), key=None)
    view = looking["view"]
    key = (by, down, holding)
    if looking["key"] != key:
        rows = range(view.count) if by < 0 else view.order(by, down)
        if holding:
            keep = [False] * view.count
            for j in range(len(view.names)):
                try:
                    keep = [a or b for a, b in zip(keep, view.holds(j, holding))]
                except Exception:
                    # Some kinds of columns have no text to search in.
                    continue
            rows = [i for i in rows if keep[i]]
        looking.update(rows=rows, key=key)
    return view, looking["rows"]


def table(value, ticket, start, count, by, down, holding):
    start = int(start)
    view, rows = look_at(value, int(by), down == "1", holding)
    part = rows[start : start + int(count)]
    columns = [[cell(shown(v)) for v in view.take(j, part)] for j in range(len(view.names))]
    kinds = [view.kind(j) for j in range(len(view.names))]
    lines = [
        "\t".join([ticket, str(start), str(len(rows)), str(view.count), str(view.all)]),
        "\t".join(cell(n) for n in view.names),
        "\t".join(("#" if number else "") + cell(kind) for kind, number in kinds),
    ]
    return "\n".join(lines + ["\t".join(row) for row in zip(*columns)])


def about(value, ticket, j):
    if looking.get("value") is value:
        view = looking["view"]
    else:
        view, _ = look_at(value)
    missing, facts, different = view.about(int(j))
    lines = [] if different is None else [f"{different:,} different values"]
    lines += [f"{what}: {fact:,}" if type(fact) is int else f"{what}: {shown(fact)}" for what, fact in facts]
    return "\n".join([ticket, j, *lines, f"Missing: {missing:,}"])


def look(kind, name, asked, space, more, tell):
    """What a function does not have itself, it may find in its file."""
    try:
        if kind != "names" and name not in space:
            space = more
        if kind == "names":
            tell("names", names(space))
        elif kind == "table":
            tell("table", table(space[name], *asked.split("\n", 5)))
        else:
            tell("about", about(space[name], *asked.split("\n")))
    except Exception as error:
        why = "It is not there any more." if isinstance(error, KeyError) else f"{type(error).__name__}: {error}"
        tell("nothing", asked.split("\n")[0] + "\n" + why)


def forget():
    looking.clear()
