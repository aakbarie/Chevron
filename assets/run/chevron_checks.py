"""Runs the tests of a project for Chevron, or only looks whether Python can read some code.

What to do arrives on standard input, one thing per line. "syntax" comes first if nothing may run, and then each
line has a file's name and its text, separated by a tab. "tests" comes first otherwise, and then each line can name
a test file to run alone ("only") or a file with changes ("changed"). This program is started in the folder that the
tests run in, which is a copy of the project. "places" asks where this Python and its packages are, because tests that
are kept in can only read what Chevron has named.

What there is to say leaves on standard output, in lines that start with the character 036.
"""

import ast
import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.pop(0)  # The folder of this script has nothing for the tests.

# Tests can keep what is printed for themselves, so this has a way out of its own.
out = os.fdopen(os.dup(1), "w", encoding="utf-8", errors="replace", newline="\n")


def escape(text):
    return str(text).replace("\\", "\\\\").replace("\r", "\\r").replace("\n", "\\n").replace("\t", "\\t")


def unescape(text):
    return re.sub(r"\\(.)", lambda m: {"n": "\n", "t": "\t", "r": "\r"}.get(m[1], m[1]), text)


def tell(kind, *fields):
    out.write("\x1e" + "\t".join([kind, *map(escape, fields)]) + "\n")
    out.flush()


def syntax(files):
    for line in files:
        name, _, text = line.partition("\t")
        try:
            compile(unescape(text), name, "exec", flags=ast.PyCF_ONLY_AST, dont_inherit=True)
        except SyntaxError as e:
            tell("wrong", name, e.lineno or 1, e.msg)
        except (ValueError, RecursionError, MemoryError) as e:
            tell("wrong", name, 1, e)


def places():
    import site

    tell("program", sys.executable)
    for folder in dict.fromkeys([os.path.dirname(os.path.dirname(sys.executable)), sys.prefix, sys.base_prefix]):
        tell("installed", folder)
    tell("packages", site.getusersitepackages())


def place(path):
    """The name of a file as the project knows it."""
    try:
        return os.path.relpath(path).replace(os.sep, "/")
    except ValueError:
        return str(path)


def is_test(name):
    return name.endswith(".py") and (name.startswith("test_") or name.endswith("_test.py"))


def remarks(changed):
    """What ruff has to say, if the project uses it."""
    settings = any(os.path.exists(n) for n in ("ruff.toml", ".ruff.toml"))
    if not settings and os.path.exists("pyproject.toml"):
        with open("pyproject.toml", encoding="utf-8", errors="replace") as f:
            settings = "[tool.ruff" in f.read()
    files = [n for n in changed if n.endswith(".py") and os.path.exists(n)]
    if not settings or not files:
        return
    import importlib.util
    import json
    import subprocess

    if importlib.util.find_spec("ruff") is None:
        return
    command = [sys.executable, "-m", "ruff", "check", "--no-cache", "--output-format", "json", "--", *files]
    done = subprocess.run(command, capture_output=True, stdin=subprocess.DEVNULL)
    try:
        found = json.loads(done.stdout)
    except ValueError:
        return
    for one in found:
        tell("remark", place(one["filename"]), (one.get("location") or {}).get("row", 1), one["message"])


class Pytest:
    """Follows pytest. A test has up to three parts, and says something once all of them are over."""

    def __init__(self):
        self.parts = {}

    def pytest_collectreport(self, report):
        if report.failed:
            file = report.nodeid.split("::")[0]
            tell("test", "failed", "This file could not be read", file, 0, str(getattr(report, "longrepr", ""))[-2000:])

    def pytest_runtest_logreport(self, report):
        state, line, message = self.parts.get(report.nodeid, ("passed", (report.location[1] or 0) + 1, ""))
        file = report.nodeid.split("::")[0]
        if report.failed:
            state = "failed"
            crash = getattr(report.longrepr, "reprcrash", None)
            message = crash.message if crash else str(report.longrepr)
            for entry in getattr(getattr(report.longrepr, "reprtraceback", None), "reprentries", []):
                spot = getattr(entry, "reprfileloc", None)
                if spot and place(os.path.abspath(spot.path)) == file:
                    line = spot.lineno
        elif report.skipped and state == "passed":
            state = "skipped"
        self.parts[report.nodeid] = (state, line, message)
        if report.when == "teardown":
            del self.parts[report.nodeid]
            name = " › ".join(report.nodeid.split("::")[1:])
            tell("test", state, name, file, line, message[:2000])


def with_pytest(pytest, files):
    tell("tool", f"pytest {pytest.__version__}, Python {sys.version.split()[0]}")
    pytest.main(["-q", "-p", "no:cacheprovider", *files], plugins=[Pytest()])


def with_unittest(files):
    import importlib.util
    import traceback
    import unittest

    class Result(unittest.TestResult):
        def say(self, state, test, error=None):
            file, line = getattr(test, "chevron_file", ""), 0
            message = ""
            if error:
                message = "".join(traceback.format_exception_only(error[0], error[1])).strip()
                for frame in traceback.extract_tb(error[2]):
                    if place(frame.filename) == file:
                        line = frame.lineno
            name = " › ".join([type(test).__name__, getattr(test, "_testMethodName", str(test))])
            tell("test", state, name, file, line, message[:2000])

        def addSuccess(self, test):
            self.say("passed", test)

        def addFailure(self, test, err):
            self.say("failed", test, err)

        def addError(self, test, err):
            self.say("failed", test, err)

        def addSkip(self, test, reason):
            self.say("skipped", test)

        def addExpectedFailure(self, test, err):
            self.say("skipped", test)

        def addUnexpectedSuccess(self, test):
            self.say("failed", test)

        def addSubTest(self, test, subtest, err):
            if err:
                self.say("failed", test, err)

    tell("tool", f"unittest, Python {sys.version.split()[0]}")
    for i, file in enumerate(files):
        sys.path.insert(0, os.path.dirname(os.path.abspath(file)))
        try:
            spec = importlib.util.spec_from_file_location(f"chevron_test_{i}", file)
            module = importlib.util.module_from_spec(spec)
            sys.modules[spec.name] = module
            spec.loader.exec_module(module)
        except Exception as e:
            tell("test", "failed", "This file could not be read", file, 0, f"{type(e).__name__}: {e}")
            continue
        finally:
            sys.path.pop(0)
        suite = unittest.defaultTestLoader.loadTestsFromModule(module)
        if suite.countTestCases() == 0 and any(n.startswith("test") and callable(v) for n, v in vars(module).items()):
            tell("lacks", "pytest")
            continue

        def mark(suite):
            for test in suite:
                if isinstance(test, unittest.TestSuite):
                    mark(test)
                else:
                    test.chevron_file = file

        mark(suite)
        suite.run(Result())


def tests(lines):
    wanted = [line.split("\t", 1) for line in lines]
    only = [name for kind, name in wanted if kind == "only"]
    sys.path[:0] = [os.getcwd(), os.path.join(os.getcwd(), "src")]
    if not only:
        remarks([name for kind, name in wanted if kind == "changed"])
    try:
        import pytest
    except ImportError:
        found = only
        if not found:
            for folder, folders, files in os.walk("."):
                folders[:] = sorted(f for f in folders if not f.startswith("."))
                found += [place(os.path.join(folder, f)) for f in sorted(files) if is_test(f)]
        with_unittest(found)
    else:
        with_pytest(pytest, only)


asked = sys.stdin.buffer.read().decode("utf-8").splitlines()
if asked and asked[0] == "syntax":
    syntax(asked[1:])
elif asked and asked[0] == "places":
    places()
elif asked and asked[0] == "tests":
    tests(asked[1:])
tell("done")
