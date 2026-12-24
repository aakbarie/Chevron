"""Runs the code that Chevron sends, in one lasting Python session.

Requests arrive on standard input, one per line: a number, "file" or "part", the file's path, the
width of a line and the code, separated by tabs. With "given" in place of "file", the code is a list of changes to the
environment. "names", "table" and "about" ask for the variables, a part of a table and a summary of one
column, see chevron_tables.py. "debug" runs a file and pauses where "marks" says, see chevron_debug.py. A line that
says "stop" interrupts what is running. Results leave on standard output. Lines that start with the character 036
carry messages for Chevron.
"""

import __future__
import _thread
import ast
import builtins
import hashlib
import importlib.util
import io
import linecache
import os
import platform
import queue
import sys
import tempfile
import threading
import time
import traceback
import types

# Code run from here on should not inherit the pipes to Chevron, or a program it starts could
# read the requests.
requests = os.fdopen(os.dup(0), encoding="utf-8", newline="\n")
replies = os.fdopen(os.dup(1), "w", encoding="utf-8", errors="backslashreplace", newline="\n")
nothing = os.open(os.devnull, os.O_RDONLY)
os.dup2(nothing, 0)
os.close(nothing)

lock = threading.Lock()


def tell(kind, text=""):
    text = text.replace("\\", "\\\\").replace("\r", "\\r").replace("\n", "\\n")
    with lock:
        replies.write(f"\x1e{kind} {text}\n")
        replies.flush()


def unescape(text):
    plain = {"n": "\n", "t": "\t", "r": "\r"}
    out = []
    letters = iter(text)
    for letter in letters:
        if letter == "\\":
            letter = next(letters, "")
            letter = plain.get(letter, letter)
        out.append(letter)
    return "".join(out)


class Stream(io.TextIOBase):
    """Takes the place of sys.stdout and sys.stderr."""

    encoding = "utf-8"

    def __init__(self, kind, number):
        self.kind = kind
        self.number = number

    def fileno(self):
        return self.number

    def writable(self):
        return True

    def write(self, text):
        if not isinstance(text, str):
            raise TypeError(f"write() needs text, not {type(text).__name__}")
        if text:
            tell(self.kind, text)
        return len(text)


def no_input(prompt=""):
    raise RuntimeError("Chevron can't ask for input yet")


# The code gets a main module of its own, so that it cannot trip over the names in this file.
main = types.ModuleType("__main__")
space = main.__dict__
FUTURE = 0
for feature in __future__.all_feature_names:
    FUTURE |= getattr(__future__, feature).compiler_flag
flags = 0


def is_drawing(value):
    if isinstance(value, (list, tuple)):
        return bool(value) and all(is_drawing(v) for v in value)
    return type(value).__module__.startswith("matplotlib")


def show(value, space):
    if value is None:
        return
    space["_"] = value
    if not is_drawing(value):
        print(repr(value))


def display(*values, **options):
    """Notebooks call this without importing it."""
    for value in values:
        if not is_drawing(value):
            print(repr(value))


sent = {}


def send_plots():
    """Show every figure that is new or has changed."""
    plt = sys.modules.get("matplotlib.pyplot")
    if plt is None:
        return
    for number in plt.get_fignums()[-20:]:
        figure = plt.figure(number)
        if not figure.axes:
            continue
        picture = io.BytesIO()
        figure.savefig(picture, format="png", dpi=200, bbox_inches="tight")
        digest = hashlib.sha256(picture.getvalue()).digest()
        if sent.get(number) == digest:
            continue
        sent[number] = digest
        handle, path = tempfile.mkstemp(prefix="chevron-plot-", suffix=".png")
        with os.fdopen(handle, "wb") as file:
            file.write(picture.getvalue())
        tell("image", path)


def close_plots():
    plt = sys.modules.get("matplotlib.pyplot")
    if plt is not None:
        plt.close("all")
    sent.clear()


def show_plots(*args, **kwargs):
    send_plots()
    close_plots()


def adopt_plots():
    """Send plt.show() to Chevron instead of a window."""
    plt = sys.modules.get("matplotlib.pyplot")
    if plt is not None and hasattr(plt, "show"):
        plt.show = show_plots


sources = {}


def remember(name, code):
    """Let error messages quote the code, which may not be saved to the file yet."""
    known = sources.setdefault(name, [])
    for i, line in enumerate(code.splitlines(keepends=True)):
        if i >= len(known):
            known.append(line)
        elif line.strip():
            known[i] = line
    linecache.cache[name] = (sum(map(len, known)), None, known, name)


def run(whole_file, name, code):
    if whole_file:
        sources.pop(name, None)
        close_plots()
        sys.argv = [name]
        folder = os.path.dirname(name)
        if folder and folder not in sys.path:
            sys.path.insert(0, folder)
    if os.path.isabs(name):
        space["__file__"] = name
    run_steps(name, code, space)


def run_steps(name, code, space):
    global flags
    remember(name, code)
    body = ast.parse(code, name).body
    for node in body:
        if node is body[-1] and isinstance(node, ast.Expr):
            show(eval(compile(ast.Expression(node.value), name, "eval", flags, True), space), space)
        else:
            step = compile(ast.Module([node], []), name, "exec", flags, True)
            flags |= step.co_flags & FUTURE
            exec(step, space)
        adopt_plots()


HERE = os.path.dirname(os.path.abspath(__file__))


def explain(error):
    # Leave out the frames that belong to Chevron.
    trace = error.__traceback__
    while trace is not None and os.path.dirname(os.path.abspath(trace.tb_frame.f_code.co_filename)) == HERE:
        trace = trace.tb_next
    return "".join(traceback.format_exception(type(error), error, trace)).rstrip("\n")


def give(changes):
    """Change the environment: NAME=value, or only a name for what has to go."""
    for change in changes.split("\n"):
        name, sign, value = change.partition("=")
        if sign:
            os.environ[name] = unescape(value)
        else:
            os.environ.pop(name, None)


parts = {}


def part(name):
    """What is in the files beside this one is only loaded once it is needed."""
    if name not in parts:
        plan = importlib.util.spec_from_file_location(name, os.path.join(HERE, name + ".py"))
        parts[name] = importlib.util.module_from_spec(plan)
        plan.loader.exec_module(parts[name])
    return parts[name]


def forget():
    if "chevron_tables" in parts:
        parts["chevron_tables"].forget()


def answer(kind, name, code, space, more):
    """Do what does not run any code. Returns whether that was it."""
    if kind == "given":
        give(code)
    elif kind in ("names", "table", "about"):
        attempt(lambda: part("chevron_tables").look(kind, unescape(name), code, space, more, tell))
    else:
        return False
    return True


# Where to pause: files, lines and conditions.
marks = []
debugger = None


def the_debugger():
    global debugger
    if debugger is None:
        debugger = part("chevron_debug").Debugger(globals())
    return debugger


def breakpoint_here(*args, **kwargs):
    the_debugger().halt(sys._getframe(1))


todo = queue.Queue()
busy = threading.Event()
# While the code is paused and nothing else runs. There is nothing to interrupt then.
waiting = threading.Event()


def listen():
    global marks
    for line in requests:
        line = line.rstrip("\n")
        if "\tmarks\t" in line[:9]:
            # Code that is running already gets to know them, too.
            rows = [row.split("\t", 2) for row in unescape(line.split("\t", 4)[4]).split("\n") if row]
            marks = [(path, int(number), condition) for number, condition, path in rows]
        elif line != "stop" or waiting.is_set():
            if line.split("\t", 2)[1:2] in (["part"], ["go"]):
                # From here on there is something to interrupt again.
                waiting.clear()
            todo.put(line)
        elif busy.is_set():
            _thread.interrupt_main()
    # Chevron has closed. Let the code clean up after itself, but not forever.
    todo.put(None)
    if busy.is_set():
        _thread.interrupt_main()
    time.sleep(2)
    os._exit(0)


def attempt(step):
    try:
        step()
    except KeyboardInterrupt:
        tell("error", "Stopped")
    except SystemExit as end:
        if end.code not in (None, 0):
            tell("error", f"The program ended with: {end.code}")
    except BaseException as error:
        tell("error", explain(error))


def serve():
    while True:
        try:
            line = todo.get()
            if line is None:
                return
            if line == "stop":
                # It came just after the end.
                continue
            number, kind, name, columns, code = line.split("\t", 4)
            os.environ["COLUMNS"] = columns
            code = unescape(code)
            if answer(kind, name, code, space, space):
                continue
            if kind not in ("file", "part", "debug"):
                # This came just after the end of what it was about, too.
                continue
            forget()
            busy.set()
            if kind == "debug":
                attempt(lambda: the_debugger().run(unescape(name), code))
            else:
                attempt(lambda: run(kind == "file", unescape(name), code))
            sys.settrace(None)
            attempt(send_plots)
            busy.clear()
            tell("done", number)
        except KeyboardInterrupt:
            # It came just too late to stop anything.
            if busy.is_set():
                busy.clear()
                tell("done", number)


if __name__ == "__main__":
    os.environ.setdefault("MPLBACKEND", "agg")
    sys.path[0] = ""
    sys.modules["__main__"] = main
    space["__builtins__"] = builtins
    builtins.input = no_input
    sys.breakpointhook = breakpoint_here
    builtins.display = display
    sys.stdout = Stream("out", 1)
    sys.stderr = Stream("note", 2)
    threading.Thread(target=listen, daemon=True).start()
    tell("ready", platform.python_version())
    serve()
