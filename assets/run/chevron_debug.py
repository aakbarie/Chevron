"""Pauses Python code where the user marked it, and goes through it step by step.

Belongs to chevron_session.py, which loads it when something is debugged for the first time. While the code is
paused, "go" lets it go on, "frame" picks one of the functions that are underway, and everything else that Chevron
asks is about the variables of that function.
"""

import ast
import ctypes
import linecache
import os
import sys
import sysconfig

# These share a line with the statement that they are in.
LITTLE = {"<lambda>", "<listcomp>", "<setcomp>", "<dictcomp>", "<genexpr>"}
# After the last line of a file's statement, which has a frame of its own, comes the next statement.
NEXT = object()


def real(path):
    return os.path.realpath(path)


def plain(path):
    return os.path.normcase(path)


def is_silent(node):
    """Whether Python never stops at a statement, because it does nothing."""
    return isinstance(node, (ast.Global, ast.Nonlocal)) or isinstance(node, ast.Expr) and isinstance(node.value, ast.Constant)


def statements(text):
    """The line on which its statement starts, for every line with code."""
    starts = {}

    def visit(body):
        for node in body:
            parts = [getattr(node, name, None) or [] for name in ("body", "orelse", "finalbody", "handlers", "cases")]
            inside = [part for part in parts if isinstance(part, list) and part]
            if not is_silent(node):
                first = min([node.lineno] + [d.lineno for d in getattr(node, "decorator_list", [])])
                last = node.end_lineno
                if inside:
                    # Only what stands above the other statements in it.
                    own = [child for child in ast.iter_child_nodes(node) if not any(child in part for part in inside)]
                    ends = [getattr(piece, "end_lineno", None) or 0 for child in own for piece in ast.walk(child)]
                    last = max([node.lineno] + ends)
                for line in range(first, last + 1):
                    starts.setdefault(line, first)
            for part in inside:
                for piece in part:
                    if isinstance(piece, ast.stmt):
                        continue
                    # What catches an error, or a case. Its first line counts.
                    head = piece.lineno if hasattr(piece, "lineno") else piece.pattern.lineno
                    starts.setdefault(head, head)
                    visit(piece.body)
                if isinstance(part[0], ast.stmt):
                    visit(part)

    visit(ast.parse(text).body)
    return starts


class File:
    """A file that belongs to the user, and where to pause in it."""

    def __init__(self, name, shown):
        self.shown = shown
        self.lines = linecache.getlines(name)
        try:
            self.starts = statements("".join(self.lines))
        except SyntaxError:
            self.starts = {}
        self.marks = {}
        self.codes = {}

    def mark(self, marks):
        """Lines without code, such as comments, stand for the next statement."""
        self.marks = {}
        self.codes = {}
        order = sorted(self.starts)
        for line, condition in marks.items():
            place = next((n for n in order if n >= line), None)
            if place is not None:
                self.marks[self.starts[place]] = condition

    def holds(self, code):
        """Whether there is a mark in a function."""
        known = self.codes.get(code)
        if known is None:
            lines = {line for _, _, line in code.co_lines()} if hasattr(code, "co_lines") else set(range(code.co_firstlineno, len(self.lines) + 1))
            known = self.codes[code] = any(self.starts.get(line, line) in self.marks for line in lines if line)
        return known


class Debugger:
    def __init__(self, session):
        self.session = session
        self.folder = real(os.getcwd())
        # On Linux the folder can go by another name, which is the one that Chevron knows.
        given = os.environ.get("PWD", "")
        self.shown = given if given and real(given) == self.folder else os.getcwd()
        self.own = plain(real(os.path.dirname(os.path.abspath(__file__))))
        self.library = plain(real(sysconfig.get_paths()["stdlib"]))
        self.start("")

    def start(self, name):
        self.name = name
        self.files = {}
        self.marks = None
        self.stepping = False
        self.home = None
        self.told = False

    # ---- Which files

    def adopt(self):
        """Take over the marks, which may be new."""
        self.marks = self.session["marks"]
        self.wanted = {}
        for name, line, condition in self.marks:
            place = plain(real(name))
            self.wanted.setdefault(place, (name, {}))[1][line] = condition
        for name, file in self.files.items():
            if file:
                file.mark(self.wanted.get(plain(real(name)), ("", {}))[1])

    def file(self, name):
        """The file behind a piece of code, or False if it is not the user's."""
        known = self.files.get(name)
        if known is None:
            known = self.files[name] = self.study(name)
        return known

    def study(self, name):
        if not os.path.isabs(name):
            return False
        place = real(name)
        wanted = self.wanted.get(plain(place))
        if wanted is None and name != self.name:
            if not self.is_ours(place):
                return False
            inside = os.path.relpath(place, self.folder)
            wanted = (os.path.join(self.shown, inside), {})
        file = File(name, name if name == self.name else wanted[0])
        if wanted:
            file.mark(wanted[1])
        return file

    def is_ours(self, place):
        folder, place = plain(self.folder), plain(place)
        if not place.startswith(os.path.join(folder, "")) or not os.path.isfile(place):
            return False
        if os.path.dirname(place) == self.own or place.startswith(os.path.join(self.library, "")):
            return False
        parts = place[len(folder) :].split(os.sep)
        return "site-packages" not in parts and not any(part.startswith(".") for part in parts)

    # ---- Following the code

    def run(self, name, code):
        """Run a whole file, and pause at the marks."""
        self.start(name)
        self.adopt()
        # Files of the user that were imported before may have changed since.
        for key, module in list(sys.modules.items()):
            path = getattr(module, "__file__", None)
            if key != "__main__" and isinstance(path, str) and path.endswith(".py") and self.is_ours(real(path)):
                del sys.modules[key]
        linecache.checkcache()
        sys.settrace(self.begin)
        try:
            self.session["run"](True, name, code)
        except (KeyboardInterrupt, SystemExit):
            raise
        except BaseException as error:
            sys.settrace(None)
            self.fail(error)
        finally:
            sys.settrace(None)

    def fail(self, error):
        """Pause where the code went wrong, so that its variables can be looked at."""
        frames = []
        trace = error.__traceback__
        while trace is not None:
            frames.append((trace.tb_frame, trace.tb_lineno))
            trace = trace.tb_next
        frames = [(f, line) for f, line in reversed(frames) if self.file(f.f_code.co_filename)]
        if not frames:
            raise error
        self.session["tell"]("error", self.session["explain"](error))
        self.pause(frames, "error")

    def begin(self, frame, event, arg):
        """Python calls this for every function that starts."""
        if self.marks is not self.session["marks"]:
            self.adopt()
            self.trace_all(frame.f_back)
        code = frame.f_code
        file = self.file(code.co_filename)
        if not file:
            return None
        if self.home is NEXT and frame.f_back is not None and frame.f_back.f_code is self.session["run_steps"].__code__:
            self.home = frame
            return self.follow(frame, file)
        if self.stepping and self.home is None or file.marks and file.holds(code):
            return self.follow(frame, file)
        return None

    def trace_all(self, frame):
        """Follow the functions that are underway already, where that is needed."""
        while frame is not None:
            file = self.file(frame.f_code.co_filename)
            wanted = file and (self.stepping and self.home in (None, frame) or file.marks and file.holds(frame.f_code))
            if wanted and frame.f_trace is None:
                frame.f_trace = self.follow(frame, file, True)
            frame = frame.f_back

    def follow(self, frame, file, underway=False):
        """Make the function that Python calls for every line of a frame."""
        starts = file.starts
        little = frame.f_code.co_name in LITTLE
        # The statement that runs, and where in the code it began. A statement on several lines counts once, until
        # a loop comes back to it.
        now = starts.get(frame.f_lineno, frame.f_lineno) if underway else None
        entry = frame.f_lasti

        def line(frame, event, arg):
            nonlocal now, entry
            if event == "line":
                here = starts.get(frame.f_lineno, frame.f_lineno)
                if here == now and frame.f_lasti > entry:
                    return line
                now, entry = here, frame.f_lasti
                if self.stepping and (self.home is None or self.home is frame):
                    self.arrive(frame, "step")
                elif here in file.marks and not (little and here in starts and starts[here] == here and frame.f_code.co_firstlineno == here):
                    why = self.applies(file.marks[here], frame)
                    if why:
                        self.arrive(frame, why)
            elif event == "return" and self.stepping and self.home is frame:
                self.leave(frame)
            return line

        return line

    def applies(self, condition, frame):
        """Whether to pause at a mark, and what to say."""
        if not condition:
            return "stop"
        try:
            return "stop" if eval(condition, frame.f_globals, frame.f_locals) else None
        except Exception as error:
            return f"unclear {type(error).__name__}: {error}"

    def leave(self, frame):
        """Go on in whoever called this."""
        caller = frame.f_back
        while caller is not None and not self.file(caller.f_code.co_filename):
            caller = caller.f_back
        self.home = caller or NEXT
        if caller is not None and caller.f_trace is None:
            caller.f_trace = self.follow(caller, self.file(caller.f_code.co_filename), True)

    def arrive(self, frame, why):
        frames = []
        now = frame
        while now is not None:
            file = self.file(now.f_code.co_filename)
            if file:
                frames.append((now, file.starts.get(now.f_lineno, now.f_lineno)))
            now = now.f_back
        how = self.pause(frames, why)
        self.stepping = how != "on"
        self.home = None
        if how == "over":
            self.home = frame
        elif how == "out":
            self.leave(frame)
        self.trace_all(frame)

    def halt(self, frame):
        """What breakpoint() does, also in code that is not debugged."""
        if self.marks is None:
            self.adopt()
        while frame is not None and not self.file(frame.f_code.co_filename):
            frame = frame.f_back
        if frame is None:
            raise RuntimeError("breakpoint() only works in a file of the open folder")
        sys.settrace(self.begin)
        self.arrive(frame, "stop")

    # ---- Paused

    def pause(self, frames, why):
        """Tell where the code is, and answer questions until it may go on."""
        session = self.session
        if why != "step":
            session["attempt"](session["send_plots"])
        rows = []
        for frame, line in frames:
            code = frame.f_code
            name = getattr(code, "co_qualname", code.co_name).replace(".<locals>", "")
            rows.append(f"{line}\t{'' if code.co_name == '<module>' else name}\t{self.file(code.co_filename).shown}")
        # Reading the variables of a function again would undo changes to them in older versions of Python.
        spaces = {}
        chosen = 0
        session["forget"]()
        session["waiting"].set()
        session["tell"]("paused", "\n".join([why.replace("\n", " "), *rows]))
        while True:
            line = session["todo"].get()
            if line is None or line == "stop":
                session["waiting"].clear()
                if line is None:
                    session["todo"].put(None)
                raise KeyboardInterrupt
            number, kind, name, columns, code = line.split("\t", 4)
            os.environ["COLUMNS"] = columns
            code = session["unescape"](code)
            if kind == "go":
                session["forget"]()
                return code
            if kind == "frame":
                chosen = min(max(int(code), 0), len(frames) - 1)
                session["forget"]()
                continue
            frame = frames[chosen][0]
            if chosen not in spaces:
                spaces[chosen] = frame.f_globals if frame.f_code.co_name == "<module>" else frame.f_locals
            space = spaces[chosen]
            if session["answer"](kind, name, code, space, frame.f_globals):
                continue
            session["forget"]()
            session["attempt"](lambda: self.run_inside(session["unescape"](name), code, frame, space))
            session["waiting"].set()
            session["tell"]("done", number)

    def run_inside(self, name, code, frame, space):
        """Run code as if it stood in a function."""
        run = self.session["run_steps"]
        if space is frame.f_globals:
            return run(name, code, space)
        # Lambdas only find what is global to them.
        whole = {**frame.f_globals, **space}
        before = dict(whole)
        try:
            run(name, code, whole)
        finally:
            for key, value in whole.items():
                if key not in before or before[key] is not value:
                    (frame.f_globals if key in frame.f_globals and key not in space else space)[key] = value
            if sys.version_info < (3, 13):
                ctypes.pythonapi.PyFrame_LocalsToFast(ctypes.py_object(frame), ctypes.c_int(0))
