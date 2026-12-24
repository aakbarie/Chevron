"""Starts the language server that tells Chevron about Python code: names, mistakes and explanations.

It is started by Chevron, answers on standard output, and ends together with Chevron.
"""

import sys

# The server can be in a folder of its own, so that the packages of the project stay as they are.
if len(sys.argv) > 1:
    sys.path.insert(1, sys.argv[1])

from pylsp.__main__ import main

sys.argv = ["pylsp", "--check-parent-process"]
main()
