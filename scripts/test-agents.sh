#!/bin/sh
# Checks Chevron against the agents that are installed on this computer.
#
# The agents get lists of servers that belong to this test, in target/agents. Your own settings stay as they
# are, and no agent is asked anything. Build Chevron first: cargo build --release
set -eu
cd "$(dirname "$0")/.."
program="$PWD/target/release/chevron"
case "$(uname -s)" in
    MINGW* | MSYS*) windows=1 program="$(cygpath -m "$program.exe")" ;;
    *) windows= ;;
esac
[ -e "$program" ] || { echo "Build Chevron first: cargo build --release"; exit 1; }

lists="$PWD/target/agents"
rm -rf "$lists"
mkdir -p "$lists/claude" "$lists/codex" "$lists/copilot" "$lists/roaming" "$lists/Flu"
printf 'library(DBI)\ncon <- connect(password = "hunter2")\n' > "$lists/Flu/load.R"
[ -z "$windows" ] || lists="$(cygpath -m "$lists")"
export CHEVRON_TEST_LISTS="$lists" CHEVRON_TEST_PROGRAM="$program"
export CLAUDE_CONFIG_DIR="$lists/claude" CODEX_HOME="$lists/codex" COPILOT_HOME="$lists/copilot"
export APPDATA="$lists/roaming" XDG_CONFIG_HOME="$lists/roaming"
export DISABLE_TELEMETRY=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1

echo "Talking to $program"
cd "$lists/Flu"
answers="$({
    echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}'
    echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    echo '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
    echo '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"load.R"}}}'
} | "$program" mcp)"
cd - > /dev/null
echo "$answers" | cut -c1-230
echo "$answers" | grep -q 'left out' || { echo "The file did not arrive"; exit 1; }
if echo "$answers" | grep -q hunter2; then echo "The password got out"; exit 1; fi

cargo test --quiet -- --ignored --nocapture with_the_installed_agents
