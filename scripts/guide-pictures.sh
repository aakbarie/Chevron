#!/usr/bin/env bash
# Copies the pictures of Chevron's own user guide from the screenshots in uat/, or in the folder CHEVRON_SHOTS. Take those first: see "Tests" in the README.
set -euo pipefail
cd "$(dirname "$0")/.."
from="${CHEVRON_SHOTS:-uat}"
mkdir -p docs/images
while read -r scene name; do
    cp "$from/$scene.png" "docs/images/$name.png"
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
K5a-upload upload
K7b-explorer-on-a-server explorer-server
E8a-foundry foundry
EM2-connect-model connect-model
EM8-own-agent-works own-agent
K8a-some-need-you servers
KA-connect-github github
93-deploy-files deploy
S3-app-agrees app
T2-rust-checked rust
62-clusters memory-alpha
F3a-search-all-projects search
Q0a-guide guide
Y0-start start
Y1-start-r start-r
Y2-tour window
Y3-commands commands
Y4-connect-agents connect-agents
Y5-what-left what-left
Z1-map-shaded map
Z3-map-wrong map-wrong
80-shared-project team
81-same-lines same-lines
95-deployed deployed
B5-board-task task
C2-git git
C6-git-publish publish
D1-all-projects all-projects
E4-api-key add-key
F2-replace-in-file replace
F5-two-pages two-pages
46a-page-read reader
46f-page-write-and-read write-and-read
G4-explained code-help
I6-report report
J0-terminal terminal
K0-open-on-a-server server
M3-tests-fail tests-fail
O1-accepted history
O6-audit-log audit-log
O8-audit-checked audit-checked
Q4-add-a-picture add-picture
U2-request-problem ask-request
LIST
echo "Look at each picture in docs/images before you commit it."
