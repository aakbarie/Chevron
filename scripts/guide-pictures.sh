#!/usr/bin/env bash
# Copies the pictures of Chevron's own user guide from the screenshots in uat/. Take those first: see "Tests" in the README.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p docs/images
while read -r scene name; do
    cp "uat/$scene.png" "docs/images/$name.png"
done <<'LIST'
R1-new-project new-project
I1b-plot results
I4-sorted-and-picked table
L1-paused paused
H4-copilot-works agent-works
M2-tests-pass review
V2-projects projects
W1-split-writes split
B2-board board
BP5-plan-proposed plan
U6-request-decide request
U7a-request-example example
E2-integrations integrations
K8a-some-need-you servers
KA-connect-github github
93-deploy-files deploy
S3-app-agrees app
T2-rust-checked rust
62-clusters memory-alpha
F3a-search-all-projects search
Q0a-guide guide
LIST
echo "Look at each picture in docs/images before you commit it."
